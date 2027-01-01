//! Accounts: a profile that names a Claude or Codex login folder (`CLAUDE_CONFIG_DIR`,
//! `CODEX_HOME`). This module lists them with who is logged in, adds one (an empty login folder
//! and the profile that points at it), says which account a space or pane runs as, and which
//! GitHub owner a repo belongs to. Only the account's email is ever read; no tokens leave the files.

use crate::model::{Config, Pane, Space};
use crate::util::expand;
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const CLAUDE_VAR: &str = "CLAUDE_CONFIG_DIR";
pub const CODEX_VAR: &str = "CODEX_HOME";
pub const GH_VAR: &str = "GH_CONFIG_DIR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn var(self) -> &'static str {
        match self {
            Agent::Claude => CLAUDE_VAR,
            Agent::Codex => CODEX_VAR,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude",
            Agent::Codex => "Codex",
        }
    }
}

/// One account (a profile) and who is logged in to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub name: String,
    pub claude_dir: Option<String>,
    pub codex_dir: Option<String>,
    pub claude_login: Option<String>,
    pub codex_login: Option<String>,
    /// 0: a profile. Else a login folder that this many panes set themselves.
    pub panes: usize,
}

impl Account {
    /// "me@example.com" (and the other one, if both), or "not signed in".
    pub fn login_text(&self) -> String {
        let mut v = Vec::new();
        if let Some(l) = &self.claude_login {
            v.push(format!("Claude {l}"));
        }
        if let Some(l) = &self.codex_login {
            v.push(format!("Codex {l}"));
        }
        if v.is_empty() {
            "not signed in".into()
        } else {
            v.join(" · ")
        }
    }
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// The email Claude Code is logged in as, from `.claude.json` in its config folder (without one
/// given, the default `~/.claude.json`).
pub fn claude_login(dir: Option<&Path>) -> Option<String> {
    let file = match dir {
        Some(d) => d.join(".claude.json"),
        None => dirs::home_dir()?.join(".claude.json"),
    };
    let v = read_json(&file)?;
    v["oauthAccount"]["emailAddress"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The email Codex is logged in as: the `email` of the id token in `auth.json` (only that claim
/// is read).
pub fn codex_login(dir: Option<&Path>) -> Option<String> {
    let file = match dir {
        Some(d) => d.join("auth.json"),
        None => dirs::home_dir()?.join(".codex").join("auth.json"),
    };
    let v = read_json(&file)?;
    let token = v["tokens"]["id_token"].as_str()?;
    let payload = token.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&b64url_decode(payload)?).ok()?;
    claims["email"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// The GitHub login of a `gh` config folder (`hosts.yml`: the first `user:` under github.com).
pub fn gh_login(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("hosts.yml")).ok()?;
    let mut in_github = false;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') {
            in_github = line.trim_end().trim_end_matches(':') == "github.com";
        } else if in_github {
            if let Some(u) = line.trim().strip_prefix("user:") {
                let u = u.trim().trim_matches('"').trim_matches('\'');
                if !u.is_empty() {
                    return Some(u.to_string());
                }
            }
        }
    }
    None
}

/// The owner in a GitHub remote URL: `https://github.com/OWNER/repo(.git)` or `git@github.com:OWNER/repo`.
pub fn owner_of_remote(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u
        .split_once("github.com/")
        .or_else(|| u.split_once("github.com:"))?
        .1;
    let owner = rest.split('/').next()?.trim();
    (!owner.is_empty()).then(|| owner.to_string())
}

/// Which GitHub owner the repo of `folder` belongs to (its `origin`), if it is on GitHub.
pub fn repo_owner(folder: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C")
        .arg(folder)
        .args(["remote", "get-url", "origin"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::util::CREATE_NO_WINDOW); // no console window
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    owner_of_remote(&String::from_utf8_lossy(&out.stdout))
}

fn dir_of(cfg: &Config, profile: &str, var: &str) -> Option<String> {
    cfg.profiles
        .get(profile)
        .and_then(|vars| vars.get(var))
        .filter(|s| !s.trim().is_empty())
        .cloned()
}

/// Every profile as an account, with who is logged in.
pub fn list(cfg: &Config) -> Vec<Account> {
    cfg.profiles
        .keys()
        .map(|name| {
            let claude_dir = dir_of(cfg, name, CLAUDE_VAR);
            let codex_dir = dir_of(cfg, name, CODEX_VAR);
            Account {
                name: name.clone(),
                claude_login: claude_dir
                    .as_ref()
                    .and_then(|d| claude_login(Some(&PathBuf::from(expand(d))))),
                codex_login: codex_dir
                    .as_ref()
                    .and_then(|d| codex_login(Some(&PathBuf::from(expand(d))))),
                claude_dir,
                codex_dir,
                panes: 0,
            }
        })
        .collect()
}

/// The accounts in use: the profiles, then the login folders that panes set themselves.
pub fn all(cfg: &Config) -> Vec<Account> {
    let mut v = list(cfg);
    for agent in [Agent::Claude, Agent::Codex] {
        let profiles: Vec<PathBuf> = v
            .iter()
            .filter(|a| a.panes == 0)
            .filter_map(|a| match agent {
                Agent::Claude => a.claude_dir.as_deref(),
                Agent::Codex => a.codex_dir.as_deref(),
            })
            .map(|d| PathBuf::from(expand(d)))
            .collect();
        let mut found: Vec<(PathBuf, String, usize)> = Vec::new();
        for p in cfg.spaces.iter().flat_map(|s| &s.panes) {
            let Some(d) = p.env.get(agent.var()).filter(|d| !d.trim().is_empty()) else {
                continue;
            };
            let at = PathBuf::from(expand(d));
            if profiles.contains(&at) {
                continue;
            }
            match found.iter_mut().find(|f| f.0 == at) {
                Some(f) => f.2 += 1,
                None => found.push((at, d.clone(), 1)),
            }
        }
        for (at, dir, panes) in found {
            let claude = matches!(agent, Agent::Claude);
            v.push(Account {
                name: folder_name(&dir),
                claude_login: claude.then(|| claude_login(Some(&at))).flatten(),
                codex_login: (!claude).then(|| codex_login(Some(&at))).flatten(),
                claude_dir: claude.then(|| dir.clone()),
                codex_dir: (!claude).then_some(dir),
                panes,
            });
        }
    }
    v
}

/// One login on this PC, and the account (profile) it has in AgentDeck, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct Login {
    pub agent: Agent,
    /// Its folder, as written in the config. None: this PC's own login (no variable set).
    pub dir: Option<String>,
    pub email: Option<String>,
    /// The account's name.
    pub account: Option<String>,
    /// The spaces that chose that account (for themselves or for a pane).
    pub spaces: Vec<String>,
    /// Panes that set the folder themselves.
    pub by_hand: usize,
}

fn login_of(agent: Agent, dir: Option<&Path>) -> Option<String> {
    match agent {
        Agent::Claude => claude_login(dir),
        Agent::Codex => codex_login(dir),
    }
}

/// The same folder, however it is written.
fn same_key(dir: &str) -> String {
    let p = expand(dir).replace('\\', "/");
    let p = p.trim_end_matches('/').to_string();
    if cfg!(windows) {
        p.to_lowercase()
    } else {
        p
    }
}

/// The spaces that run something as the account `name` with `agent`'s login.
pub fn spaces_using(cfg: &Config, name: &str) -> Vec<String> {
    cfg.spaces
        .iter()
        .filter(|s| {
            s.profile.as_deref() == Some(name)
                || s.panes.iter().any(|p| p.profile.as_deref() == Some(name))
        })
        .map(|s| s.name.clone().unwrap_or_else(|| s.id.clone()))
        .collect()
}

/// Every login of this PC: its own, the `.claude-*` and `.codex-*` folders of the home folder,
/// and the folders accounts and panes point at.
pub fn logins(cfg: &Config) -> Vec<Login> {
    match dirs::home_dir() {
        Some(home) => logins_in(cfg, &home),
        None => Vec::new(),
    }
}

fn logins_in(cfg: &Config, home: &Path) -> Vec<Login> {
    let mut out: Vec<Login> = Vec::new();
    for (agent, base, marker) in [
        (Agent::Claude, ".claude", ".claude.json"),
        (Agent::Codex, ".codex", "auth.json"),
    ] {
        let start = out.len();
        let mut seen: Vec<String> = Vec::new();
        // this PC's own: the variable of the system when set, else the usual folder
        let system = std::env::var(agent.var())
            .ok()
            .filter(|d| !d.trim().is_empty());
        let usual = home.join(base);
        seen.push(same_key(
            &system
                .clone()
                .unwrap_or_else(|| usual.display().to_string()),
        ));
        let email = login_of(agent, system.as_deref().map(Path::new));
        out.push(Login {
            agent,
            dir: None,
            email,
            account: None,
            spaces: Vec::new(),
            by_hand: 0,
        });
        // the accounts
        for (name, vars) in &cfg.profiles {
            let Some(d) = vars.get(agent.var()).filter(|d| !d.trim().is_empty()) else {
                continue;
            };
            seen.push(same_key(d));
            out.push(Login {
                agent,
                dir: Some(d.clone()),
                email: login_of(agent, Some(Path::new(&expand(d)))),
                account: Some(name.clone()),
                spaces: spaces_using(cfg, name),
                by_hand: 0,
            });
        }
        // folders panes set themselves, then the ones lying in the home folder
        let mut others: Vec<String> = cfg
            .spaces
            .iter()
            .flat_map(|s| &s.panes)
            .filter_map(|p| p.env.get(agent.var()))
            .filter(|d| !d.trim().is_empty())
            .cloned()
            .collect();
        let mut here: Vec<String> = std::fs::read_dir(home)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with(&format!("{base}-")) && home.join(n).join(marker).is_file())
            .collect();
        here.sort();
        others.extend(here.iter().map(|n| crate::util::in_home(n)));
        for d in others {
            // the home folder's entries are compared where they really are
            let real = match d.strip_prefix(&crate::util::in_home("")) {
                Some(n) if here.iter().any(|h| h == n) => home.join(n).display().to_string(),
                _ => d.clone(),
            };
            let key = same_key(&real);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            out.push(Login {
                agent,
                email: login_of(agent, Some(Path::new(&expand(&real)))),
                dir: Some(d),
                account: None,
                spaces: Vec::new(),
                by_hand: 0,
            });
        }
        for l in &mut out[start..] {
            let Some(d) = &l.dir else { continue };
            let key = same_key(d);
            l.by_hand = cfg
                .spaces
                .iter()
                .flat_map(|s| &s.panes)
                .filter(|p| p.env.get(agent.var()).is_some_and(|v| same_key(v) == key))
                .count();
        }
        // nothing of this agent on this PC: no row for it
        if out.len() == start + 1 && out[start].email.is_none() && !usual.is_dir() {
            out.pop();
        }
    }
    out
}

/// The name given to this PC's own login of `agent`.
pub fn pc_name(cfg: &Config, agent: Agent) -> Option<&str> {
    match agent {
        Agent::Claude => &cfg.settings.pc_claude_name,
        Agent::Codex => &cfg.settings.pc_codex_name,
    }
    .as_deref()
    .filter(|n| !n.trim().is_empty())
}

/// Who this PC's own login of `agent` is.
pub fn pc_email(agent: Agent) -> Option<String> {
    let none = Default::default();
    login_of(agent, system_folder(agent, &none).as_deref())
}

/// `typed` made into a name: an account that differs only in capitals is that account.
fn account_name(cfg: &Config, typed: &str) -> String {
    let name = clean_name(typed);
    let known = cfg.profiles.keys().map(String::as_str).chain(
        [Agent::Claude, Agent::Codex]
            .into_iter()
            .filter_map(|a| pc_name(cfg, a)),
    );
    let mut known = known;
    known
        .find(|k| k.eq_ignore_ascii_case(&name))
        .map(String::from)
        .unwrap_or(name)
}

/// Call this PC's own login of `agent` `typed` (empty: no name). Claude's and Codex's may be
/// one name; another login of the same agent may not have it.
pub fn name_pc_login(cfg: &mut Config, agent: Agent, typed: &str) -> Result<()> {
    let name = account_name(cfg, typed);
    if cfg
        .profiles
        .get(&name)
        .is_some_and(|v| v.contains_key(agent.var()))
    {
        bail!("another {} login is called {name}", agent.name());
    }
    let name = Some(name).filter(|n| !n.is_empty());
    match agent {
        Agent::Claude => cfg.settings.pc_claude_name = name,
        Agent::Codex => cfg.settings.pc_codex_name = name,
    }
    Ok(())
}

/// Whether some signed-in login of this PC has no name yet (worth asking once).
pub fn some_unnamed(cfg: &Config) -> bool {
    !unnamed(cfg, logins(cfg)).is_empty()
}

/// Name the login folder `dir` as an account. Returns the name used. `cfg` still needs saving.
pub fn adopt(cfg: &mut Config, name: &str, agent: Agent, dir: &str) -> Result<String> {
    let name = profile_name(&account_name(cfg, name));
    if name.is_empty() {
        bail!("give the account a name (letters, digits, - and _)");
    }
    if is_pc_name(cfg, agent, &name) {
        let email = login_of(agent, Some(Path::new(&expand(dir))));
        if email.is_some() && email == pc_email(agent) {
            return Ok(name);
        }
        bail!("another {} login is called {name}", agent.name());
    }
    let vars = cfg.profiles.entry(name.clone()).or_default();
    if vars
        .get(agent.var())
        .is_some_and(|d| same_key(d) != same_key(dir))
    {
        bail!("{name} already has another {} login", agent.name());
    }
    vars.insert(agent.var().into(), dir.to_string());
    Ok(name)
}

/// Take `agent`'s login out of the account `name` (its folder stays). Refused while a space
/// uses the account and nothing else would be left of it.
pub fn remove(cfg: &mut Config, name: &str, agent: Agent) -> Result<()> {
    let used = spaces_using(cfg, name);
    let Some(vars) = cfg.profiles.get_mut(name) else {
        return Ok(());
    };
    let only = vars.keys().all(|k| k == agent.var());
    if only && !used.is_empty() {
        bail!(
            "{name} is used by {}: choose another account there first",
            used.join(", ")
        );
    }
    vars.remove(agent.var());
    if only {
        cfg.profiles.remove(name);
    }
    Ok(())
}

/// One thing that can be chosen as an account: its name ("" for none) and who is signed in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    pub name: String,
    /// What it is shown as.
    pub title: String,
    pub claude: Option<String>,
    pub codex: Option<String>,
}

/// Shown for a login whose email can't be read (an API key, or never signed in).
pub const UNKNOWN: &str = "not identified";

fn choice(cfg: &Config, profile: &str) -> Choice {
    let who = |agent: Agent| match dir_of(cfg, profile, agent.var()) {
        Some(d) => Some(
            login_of(agent, Some(Path::new(&expand(&d)))).unwrap_or_else(|| UNKNOWN.to_string()),
        ),
        // no folder of its own: this PC's login runs, shown when it goes by this name
        None => pc_name(cfg, agent)
            .filter(|n| *n == profile)
            .and_then(|_| pc_email(agent)),
    };
    Choice {
        name: profile.to_string(),
        title: profile.to_string(),
        claude: who(Agent::Claude),
        codex: who(Agent::Codex),
    }
}

/// The choice of no account: this PC's own logins, under Claude's name for it. A Codex login
/// called something else that an account has is shown there, not here.
fn pc_choice(cfg: &Config) -> Choice {
    let claude = pc_name(cfg, Agent::Claude);
    let codex = pc_name(cfg, Agent::Codex);
    let elsewhere = codex.is_some_and(|c| Some(c) != claude && cfg.profiles.contains_key(c));
    let title = match (claude, codex) {
        (Some(a), Some(b)) if a != b && !elsewhere => format!("{a} / {b}"),
        (Some(a), _) => a.to_string(),
        (None, Some(b)) if !elsewhere => b.to_string(),
        _ => "This PC's login".to_string(),
    };
    Choice {
        name: String::new(),
        title,
        claude: pc_email(Agent::Claude),
        codex: pc_email(Agent::Codex).filter(|_| !elsewhere),
    }
}

/// The name a login without one is offered under: from its folder (".claude-work" is
/// "work"), with a number when an account has that name already.
fn offered_name(cfg: &Config, dir: &str) -> String {
    let base = profile_name(&folder_name(dir));
    let base = if base.is_empty() {
        "account".to_string()
    } else {
        base
    };
    let mut name = base.clone();
    let mut n = 2;
    while cfg.profiles.contains_key(&name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
}

/// The signed-in logins with no name yet, each with the name it is offered under: a Claude
/// and a Codex folder may share one ("work"), two folders of the same agent may not.
fn unnamed(cfg: &Config, found: Vec<Login>) -> Vec<(String, Login)> {
    let mut out: Vec<(String, Login)> = Vec::new();
    for l in found {
        let (None, Some(dir)) = (&l.account, &l.dir) else {
            continue;
        };
        // the same login as this PC's, already named: not asked again
        if pc_name(cfg, l.agent).is_some() && l.email.is_some() && l.email == pc_email(l.agent) {
            continue;
        }
        let base = offered_name(cfg, dir);
        let mut name = base.clone();
        let mut n = 2;
        while cfg.profiles.contains_key(&name)
            || out.iter().any(|(o, x)| *o == name && x.agent == l.agent)
        {
            name = format!("{base}-{n}");
            n += 1;
        }
        out.push((name, l));
    }
    out
}

/// What can be chosen as an account. The first is no account (this PC's own login), then the
/// accounts, then the logins of this PC that have no name yet.
pub fn choices(cfg: &Config) -> Vec<Choice> {
    let mut v = vec![pc_choice(cfg)];
    v.extend(cfg.profiles.keys().map(|p| choice(cfg, p)));
    for (name, l) in unnamed(cfg, logins(cfg)) {
        let i = match v.iter().position(|c| c.name == name) {
            Some(i) => i,
            None => {
                v.push(Choice {
                    title: name.clone(),
                    name,
                    ..Default::default()
                });
                v.len() - 1
            }
        };
        let who = Some(l.email.unwrap_or_else(|| UNKNOWN.to_string()));
        match l.agent {
            Agent::Claude => v[i].claude = who,
            Agent::Codex => v[i].codex = who,
        }
    }
    v
}

/// Give a name to every login `cfg` chooses that has none yet (picked from `choices`, which
/// was read from `before`: a folder a pane set itself may be gone from `cfg` already).
pub fn ensure_all(cfg: &mut Config, before: &Config) {
    let wanted: Vec<String> = cfg
        .spaces
        .iter()
        .flat_map(|s| std::iter::once(&s.profile).chain(s.panes.iter().map(|p| &p.profile)))
        .flatten()
        .filter(|p| !p.is_empty() && !cfg.profiles.contains_key(*p))
        .cloned()
        .collect();
    if wanted.is_empty() {
        return;
    }
    for (name, l) in unnamed(before, logins(before)) {
        if let (true, Some(dir)) = (wanted.contains(&name), l.dir) {
            cfg.profiles
                .entry(name)
                .or_default()
                .insert(l.agent.var().into(), dir);
        }
    }
}

/// Whether two folders are the same one, however they are written.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    same_key(&a.display().to_string()) == same_key(&b.display().to_string())
}

/// The folder a variable names, in `env` or the system's. None: the agent's usual one (which
/// Claude reads differently from the same folder named).
fn system_folder(
    agent: Agent,
    env: &std::collections::BTreeMap<String, String>,
) -> Option<PathBuf> {
    env.get(agent.var())
        .cloned()
        .or_else(|| std::env::var(agent.var()).ok())
        .filter(|d| !d.trim().is_empty())
        .map(|d| PathBuf::from(expand(&d)))
}

/// The login folder a launch with `env` uses for `agent`.
pub fn folder_used(agent: Agent, env: &std::collections::BTreeMap<String, String>) -> PathBuf {
    system_folder(agent, env).unwrap_or_else(|| {
        let base = match agent {
            Agent::Claude => ".claude",
            Agent::Codex => ".codex",
        };
        dirs::home_dir().unwrap_or_default().join(base)
    })
}

/// The file of Claude conversation `id` in the login folder `dir`, if it has it.
pub fn conversation_in(dir: &Path, id: &str) -> Option<PathBuf> {
    let file = format!("{id}.jsonl");
    std::fs::read_dir(dir.join("projects"))
        .ok()?
        .filter_map(|e| e.ok())
        .map(|p| p.path().join(&file))
        .find(|p| p.is_file())
}

/// Copy a Claude conversation from one login folder to another, so that account can resume it.
pub fn carry_conversation(from: &Path, to: &Path, id: &str) -> Result<()> {
    let Some(file) = conversation_in(from, id) else {
        bail!("its conversation was not found");
    };
    let project = file
        .parent()
        .and_then(|p| p.file_name())
        .unwrap_or_default();
    let dir = to.join("projects").join(project);
    let target = dir.join(format!("{id}.jsonl"));
    // never over a copy that went on after this one (nor over itself)
    let written = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if target.is_file() && written(&target) >= written(&file) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::copy(&file, target)?;
    Ok(())
}

/// A profile name made of letters, digits, `-` and `_`.
fn clean_name(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// `name` as the config accepts a profile: lowercase letters, digits, `-` and `_`.
fn profile_name(name: &str) -> String {
    clean_name(&crate::util::unaccent(name))
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c if c.is_ascii_alphanumeric() || c == '_' => c,
            _ => '-',
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// Whether this PC's own login of `agent` goes by the profile name `name`.
fn is_pc_name(cfg: &Config, agent: Agent, name: &str) -> bool {
    pc_name(cfg, agent).is_some_and(|p| profile_name(p) == name)
}

/// Where a new account's login folder goes: `~\.claude-<name>` or `~\.codex-<name>` (`~` is this
/// PC's home, so the same config works on every PC).
pub fn default_dir(agent: Agent, name: &str) -> String {
    match agent {
        Agent::Claude => crate::util::in_home(&format!(".claude-{name}")),
        Agent::Codex => crate::util::in_home(&format!(".codex-{name}")),
    }
}

/// Add an account: a profile `name` pointing at a new, empty login folder for `agent`. If the
/// profile exists already, the agent's variable is added to it. Returns (profile name, folder).
/// `cfg` still needs saving; the folder is created, to be logged in to.
pub fn add(cfg: &mut Config, name: &str, agent: Agent) -> Result<(String, PathBuf)> {
    let name = profile_name(&account_name(cfg, name));
    if name.is_empty() {
        bail!("give the account a name (letters, digits, - and _)");
    }
    if is_pc_name(cfg, agent, &name) {
        bail!("this PC's {} login is already called {name}", agent.name());
    }
    let dir = cfg
        .profiles
        .get(&name)
        .and_then(|v| v.get(agent.var()))
        .cloned()
        .unwrap_or_else(|| default_dir(agent, &name));
    let real = PathBuf::from(expand(&dir));
    std::fs::create_dir_all(&real)?;
    cfg.profiles
        .entry(name.clone())
        .or_default()
        .insert(agent.var().into(), dir);
    Ok((name, real))
}

/// The program and folder to log in to an account: run `program` with `var` set to `dir`.
pub fn login_command(agent: Agent) -> (&'static str, &'static [&'static str]) {
    match agent {
        Agent::Claude => ("claude", &[]),
        Agent::Codex => ("codex", &["login"]),
    }
}

/// Shell text that sets `var` for what follows in the login window.
pub(crate) fn set_var(var: &str, value: &str) -> String {
    if cfg!(windows) {
        format!("$env:{var}='{}'; ", value.replace('\'', "''"))
    } else {
        format!("export {var}='{}'; ", value.replace('\'', "'\\''"))
    }
}

/// The shell text (PowerShell on Windows, sh elsewhere) that runs the login of `agent` with its folder variable set to `dir`.
pub fn login_script(agent: Agent, dir: &str) -> String {
    let (prog, args) = login_command(agent);
    let mut s = set_var(agent.var(), &expand(dir));
    s.push_str(prog);
    for a in args {
        s.push(' ');
        s.push_str(a);
    }
    s
}

/// Open a terminal window to log in to the account whose folder is `dir` (Claude: type /login
/// in it; Codex: it runs `codex login`). The window stays open.
pub fn open_login(agent: Agent, dir: &str) -> Result<()> {
    let script = login_script(agent, dir);
    run_in_window(script)
}

/// Open a terminal that says who `dir` (None: this PC's own login) is: Claude itself (type
/// /status in it), or Codex's status command.
pub fn open_check(agent: Agent, dir: Option<&str>) -> Result<()> {
    let mut script = match dir {
        Some(d) => set_var(agent.var(), &expand(d)),
        None => String::new(),
    };
    script.push_str(match agent {
        Agent::Claude => "claude",
        Agent::Codex => "codex login status",
    });
    run_in_window(script)
}

/// Which agent's login a folder holds, by the files in it.
pub fn agent_of_folder(dir: &Path) -> Option<Agent> {
    if dir.join("auth.json").is_file() || dir.join("config.toml").is_file() {
        Some(Agent::Codex)
    } else if dir.join(".claude.json").is_file() || dir.join("projects").is_dir() {
        Some(Agent::Claude)
    } else {
        None
    }
}

/// Open a terminal window to log in to this PC's own login (no folder variable set).
pub fn open_default_login(agent: Agent) -> Result<()> {
    let (prog, args) = login_command(agent);
    let mut script = prog.to_string();
    for a in args {
        script.push(' ');
        script.push_str(a);
    }
    run_in_window(script)
}

fn run_in_window(script: String) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .args([
                "/c",
                "start",
                "AgentDeck login",
                "powershell",
                "-NoExit",
                "-Command",
            ])
            .arg(script)
            .creation_flags(crate::util::CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    crate::util::open_terminal(&script)
}

/// The profile a pane runs as: its own, else its space's.
pub fn profile_of<'a>(space: &'a Space, pane: Option<&'a Pane>) -> Option<&'a str> {
    pane.and_then(|p| p.profile.as_deref())
        .or(space.profile.as_deref())
        .filter(|s| !s.is_empty())
}

/// The account a space runs as, for showing: (profile or "default", who is logged in).
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub profile: String,
    pub login: Option<String>,
}

/// Who the agent of `pane` (or of the space, when None) logs in as: by the login folder it is
/// started with, in the order a launch applies them (the profile, then the pane's own variables).
pub fn label(cfg: &Config, space: &Space, pane: Option<&Pane>) -> Label {
    let agent = pane
        .and_then(|p| p.agent.as_ref())
        .map(|a| a.kind)
        .or_else(|| {
            space
                .panes
                .iter()
                .find_map(|p| p.agent.as_ref().map(|a| a.kind))
        });
    let codex = matches!(agent, Some(crate::model::AgentKind::Codex));
    let var = if codex { CODEX_VAR } else { CLAUDE_VAR };
    let profile = profile_of(space, pane);
    let own = pane
        .and_then(|p| p.env.get(var))
        .filter(|d| !d.trim().is_empty());
    let dir = own
        .cloned()
        .or_else(|| profile.and_then(|p| dir_of(cfg, p, var)));
    // a folder set on the pane itself is named after it: ".claude-personal" is "personal"
    let named = own.map(|d| folder_name(d));
    let dir = dir.as_ref().map(|d| PathBuf::from(expand(d)));
    let login = if codex {
        codex_login(dir.as_deref())
    } else {
        claude_login(dir.as_deref())
    };
    Label {
        profile: named.unwrap_or_else(|| {
            let agent = if codex { Agent::Codex } else { Agent::Claude };
            profile
                .or_else(|| pc_name(cfg, agent))
                .unwrap_or("default")
                .to_string()
        }),
        login,
    }
}

fn folder_name(dir: &str) -> String {
    let last = dir
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(dir);
    [".claude-", ".codex-"]
        .iter()
        .find_map(|p| last.strip_prefix(p))
        .unwrap_or(last)
        .to_string()
}

/// A note when the space's repo belongs to a different GitHub account than the one the space acts
/// as (its `gh` login): "repo of X, this space acts as Y". An organization the account belongs to
/// looks the same, so it is a hint, not an error. None when there is nothing to compare.
pub fn owner_mismatch(space: &Space) -> Option<String> {
    let gh = space
        .git_identity
        .as_ref()
        .and_then(|g| g.gh_config.as_deref())
        .filter(|s| !s.trim().is_empty())?;
    let login = gh_login(&PathBuf::from(expand(gh)))?;
    let folder = space.folder.as_deref()?;
    let owner = repo_owner(&PathBuf::from(expand(folder)))?;
    if owner.eq_ignore_ascii_case(&login) {
        None
    } else {
        Some(format!("repo of {owner}, this space acts as {login}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_folder_set_on_panes_is_listed_once() {
        let cfg: Config = toml::from_str(
            r#"
            [profiles.work]
            CLAUDE_CONFIG_DIR = "/x/.claude-work"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "one"
            env = { CLAUDE_CONFIG_DIR = "/x/.claude-home" }
            [[spaces.panes]]
            id = "two"
            env = { CLAUDE_CONFIG_DIR = "/x/.claude-home" }
            [[spaces.panes]]
            id = "three"
            env = { CLAUDE_CONFIG_DIR = "/x/.claude-work" }
            "#,
        )
        .unwrap();
        let got: Vec<(String, usize)> = all(&cfg).into_iter().map(|a| (a.name, a.panes)).collect();
        assert_eq!(got, [("work".to_string(), 0), ("home".to_string(), 2)]);
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agentdeck-acc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn carrying_never_replaces_a_later_conversation() {
        let d = tmp("carry");
        let (a, b) = (d.join("a"), d.join("b"));
        for (dir, text) in [(&a, "old"), (&b, "newer")] {
            std::fs::create_dir_all(dir.join("projects/p")).unwrap();
            std::fs::write(dir.join("projects/p/s.jsonl"), text).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        carry_conversation(&a, &b, "s").unwrap();
        carry_conversation(&a, &a, "s").unwrap();
        let read = |d: &Path| std::fs::read_to_string(d.join("projects/p/s.jsonl")).unwrap();
        assert_eq!((read(&a), read(&b)), ("old".into(), "newer".into()));
        carry_conversation(&b, &a, "s").unwrap();
        assert_eq!(read(&a), "newer");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn claude_login_is_the_email_only() {
        let d = tmp("claude");
        assert_eq!(claude_login(Some(&d)), None);
        std::fs::write(
            d.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"a@b.co","organizationUuid":"x"},"userID":"secret"}"#,
        )
        .unwrap();
        assert_eq!(claude_login(Some(&d)).as_deref(), Some("a@b.co"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn codex_login_reads_the_token_email() {
        let d = tmp("codex");
        // header.payload.signature with payload {"email":"c@d.io"}
        let payload = "eyJlbWFpbCI6ImNAZC5pbyJ9";
        std::fs::write(
            d.join("auth.json"),
            format!(r#"{{"tokens":{{"id_token":"aaa.{payload}.sig","access_token":"nope"}}}}"#),
        )
        .unwrap();
        assert_eq!(codex_login(Some(&d)).as_deref(), Some("c@d.io"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gh_login_and_owner_parse() {
        let d = tmp("gh");
        std::fs::write(
            d.join("hosts.yml"),
            "github.com:\n    user: octocat\n    git_protocol: https\n",
        )
        .unwrap();
        assert_eq!(gh_login(&d).as_deref(), Some("octocat"));
        assert_eq!(
            owner_of_remote("https://github.com/Acme/repo.git").as_deref(),
            Some("Acme")
        );
        assert_eq!(
            owner_of_remote("git@github.com:me/x.git\n").as_deref(),
            Some("me")
        );
        assert_eq!(owner_of_remote("https://gitlab.com/a/b"), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn adding_an_account_makes_the_profile_and_folder() {
        let home = tmp("add");
        std::env::set_var("AGENTDECK_ACC_TEST", home.display().to_string());
        let mut cfg = Config::default();
        // the default folder is under the user's home, so check the profile only and clean up
        let (name, dir) = add(&mut cfg, " Work Acct! ", Agent::Claude).unwrap();
        assert_eq!(name, "work-acct");
        assert!(dir.is_dir());
        assert_eq!(
            cfg.profiles["work-acct"][CLAUDE_VAR],
            crate::util::in_home(".claude-work-acct")
        );
        // the same account for Codex adds a second variable
        let (_, dir2) = add(&mut cfg, "work-acct", Agent::Codex).unwrap();
        assert_eq!(cfg.profiles["work-acct"].len(), 2);
        assert!(add(&mut cfg, "  ", Agent::Claude).is_err());
        let list = list(&cfg);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].login_text(), "not signed in");
        // and the config can be saved with it
        assert!(crate::validate::validate(&cfg)
            .iter()
            .all(|p| !p.message.contains("slugs")));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    #[cfg(windows)]
    fn the_login_script_sets_the_folder_and_runs_the_agent() {
        assert_eq!(
            login_script(Agent::Claude, "C:\\a b\\it's"),
            "$env:CLAUDE_CONFIG_DIR='C:\\a b\\it''s'; claude"
        );
        assert_eq!(
            login_script(Agent::Codex, "D:\\x"),
            "$env:CODEX_HOME='D:\\x'; codex login"
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn the_login_script_quotes_the_folder_for_sh() {
        assert_eq!(
            login_script(Agent::Codex, "/tmp/it's a"),
            "export CODEX_HOME='/tmp/it'\\''s a'; codex login"
        );
    }

    #[test]
    fn a_label_follows_the_pane_then_the_space_profile() {
        let mut cfg = Config::default();
        cfg.profiles.insert("p1".into(), Default::default());
        let mut s = Space {
            id: "a".into(),
            profile: Some("p1".into()),
            ..Default::default()
        };
        assert_eq!(label(&cfg, &s, None).profile, "p1");
        let pane = Pane {
            id: "x".into(),
            profile: Some("p2".into()),
            ..Default::default()
        };
        s.panes.push(pane.clone());
        assert_eq!(label(&cfg, &s, Some(&pane)).profile, "p2");
        s.profile = None;
        let none = Pane::default();
        assert_eq!(label(&cfg, &s, Some(&none)).profile, "default");
    }
}

#[cfg(test)]
mod pane_folder_tests {
    use super::*;

    #[test]
    fn a_folder_set_on_the_pane_is_the_account_shown() {
        assert_eq!(folder_name("C:\\Users\\me\\.claude-personal"), "personal");
        assert_eq!(folder_name("~/.codex-work/"), "work");
        assert_eq!(folder_name("D:\\logins\\side"), "side");
        let mut pane = Pane::default();
        pane.env
            .insert(CLAUDE_VAR.into(), "C:\\nowhere\\.claude-personal".into());
        let l = label(&Config::default(), &Space::default(), Some(&pane));
        assert_eq!(l.profile, "personal");
    }
}

#[cfg(test)]
mod login_tests {
    use super::*;

    #[test]
    fn logins_are_found_named_and_removed() {
        let home = std::env::temp_dir().join(format!("agentdeck-logins-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".claude-side")).unwrap();
        std::fs::create_dir_all(home.join(".claude-empty")).unwrap();
        std::fs::write(
            home.join(".claude-side").join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"side@example.com"}}"#,
        )
        .unwrap();
        let mut cfg = Config::default();
        let found = logins_in(&cfg, &home);
        let side: Vec<&Login> = found
            .iter()
            .filter(|l| l.agent == Agent::Claude && l.dir.is_some())
            .collect();
        assert_eq!(side.len(), 1, "a folder without a login file is not one");
        assert_eq!(side[0].email.as_deref(), Some("side@example.com"));
        let dir = side[0].dir.clone().unwrap();
        assert_eq!(
            adopt(&mut cfg, "my side", Agent::Claude, &dir).unwrap(),
            "my-side"
        );
        assert!(adopt(&mut cfg, "my-side", Agent::Claude, "/elsewhere").is_err());
        cfg.spaces.push(Space {
            id: "a".into(),
            profile: Some("my-side".into()),
            ..Default::default()
        });
        assert!(
            remove(&mut cfg, "my-side", Agent::Claude).is_err(),
            "in use"
        );
        cfg.spaces.clear();
        remove(&mut cfg, "my-side", Agent::Claude).unwrap();
        assert!(cfg.profiles.is_empty());
        assert_eq!(offered_name(&cfg, "~/.claude-work"), "work");
        cfg.profiles.entry("work".into()).or_default();
        assert_eq!(offered_name(&cfg, "~/.claude-work"), "work-2");
        let login = |agent, dir: &str| Login {
            agent,
            dir: Some(dir.into()),
            email: Some("a@example.com".into()),
            account: None,
            spaces: Vec::new(),
            by_hand: 0,
        };
        let names: Vec<String> = unnamed(
            &cfg,
            vec![
                login(Agent::Claude, "~/.claude-side"),
                login(Agent::Claude, "/other/.claude-side"),
                login(Agent::Codex, "~/.codex-side"),
            ],
        )
        .into_iter()
        .map(|x| x.0)
        .collect();
        assert_eq!(names, ["side", "side-2", "side"]);
        name_pc_login(&mut cfg, Agent::Claude, "office").unwrap();
        assert!(adopt(&mut cfg, "office", Agent::Claude, "/x").is_err());
        // Codex's may share it, however it is written
        name_pc_login(&mut cfg, Agent::Codex, "Office").unwrap();
        assert_eq!(cfg.settings.pc_codex_name.as_deref(), Some("office"));
        adopt(&mut cfg, "home", Agent::Claude, "/h").unwrap();
        assert!(name_pc_login(&mut cfg, Agent::Claude, "Home").is_err());
        name_pc_login(&mut cfg, Agent::Codex, "Home").unwrap();
        assert_eq!(cfg.settings.pc_codex_name.as_deref(), Some("home"));
        assert_eq!(pc_choice(&cfg).title, "office");
        // the conversation goes along to another login
        let (from, to) = (home.join(".claude-side"), home.join(".claude-empty"));
        std::fs::create_dir_all(from.join("projects").join("p")).unwrap();
        std::fs::write(from.join("projects").join("p").join("abc.jsonl"), "{}").unwrap();
        assert!(conversation_in(&to, "abc").is_none());
        carry_conversation(&from, &to, "abc").unwrap();
        assert!(conversation_in(&to, "abc").is_some());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_typed_name_becomes_one_the_config_accepts() {
        for (typed, want) in [
            ("Work Claude", "work-claude"),
            ("  Personal ", "personal"),
            ("Diseño_2", "diseno_2"),
            ("!!!", ""),
        ] {
            assert_eq!(profile_name(typed), want, "{typed}");
        }
    }
}
