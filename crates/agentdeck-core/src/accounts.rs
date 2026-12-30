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
    let name = clean_name(name);
    if name.is_empty() {
        bail!("give the account a name (letters, digits, - and _)");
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

/// The PowerShell text that runs the login of `agent` with its folder variable set to `dir`.
pub fn login_script(agent: Agent, dir: &str) -> String {
    let (prog, args) = login_command(agent);
    let dir = expand(dir).replace('\'', "''");
    let mut s = format!("$env:{}='{}'; ", agent.var(), dir);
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
    {
        let _ = script;
        bail!("logging in from here is for Windows")
    }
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
        profile: named.unwrap_or_else(|| profile.unwrap_or("default").to_string()),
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
        assert_eq!(name, "Work-Acct");
        assert!(dir.is_dir());
        assert_eq!(
            cfg.profiles["Work-Acct"][CLAUDE_VAR],
            crate::util::in_home(".claude-Work-Acct")
        );
        // the same account for Codex adds a second variable
        let (_, dir2) = add(&mut cfg, "Work-Acct", Agent::Codex).unwrap();
        assert_eq!(cfg.profiles["Work-Acct"].len(), 2);
        assert!(add(&mut cfg, "  ", Agent::Claude).is_err());
        let list = list(&cfg);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].login_text(), "not signed in");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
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
