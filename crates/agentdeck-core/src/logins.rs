//! Git logins: who spaces commit and push as, in one list (the window's Logins).
//!
//! A login is a [`GitIdentity`]: the name and email on commits, and how pushes prove who you are
//! (a GitHub CLI login folder, `GH_CONFIG_DIR`, or an SSH key). Saved ones live in the config's
//! `git_logins`; the ones spaces have without a saved name show too, so every login in use is
//! here. Giving a login to a space copies it into the space's `git_identity`.

use crate::accounts::gh_login;
use crate::model::{Config, GitIdentity};
use crate::util::expand;
use anyhow::Result;
use std::path::PathBuf;

/// One login, and who uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct Login {
    /// Its saved name; for one only a space has, "<space name>'s".
    pub name: String,
    pub identity: GitIdentity,
    /// Saved in `git_logins` (else only some space has it).
    pub saved: bool,
    /// The GitHub account its GitHub CLI folder is signed in to.
    pub gh_user: Option<String>,
    /// The spaces that use it: (id, name).
    pub spaces: Vec<(String, String)>,
}

fn set(o: &Option<String>) -> Option<&str> {
    o.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Two identities are the same login when all their fields are.
pub fn same(a: &GitIdentity, b: &GitIdentity) -> bool {
    set(&a.name) == set(&b.name)
        && set(&a.email) == set(&b.email)
        && set(&a.ssh_key) == set(&b.ssh_key)
        && set(&a.gh_config) == set(&b.gh_config)
}

/// The GitHub user of a login's GitHub CLI folder, if it has one and is signed in.
pub fn gh_user(i: &GitIdentity) -> Option<String> {
    set(&i.gh_config).and_then(|d| gh_login(&PathBuf::from(expand(d))))
}

/// Every login: the saved ones first, then the ones only spaces have.
pub fn all(cfg: &Config) -> Vec<Login> {
    let mut v: Vec<Login> = cfg
        .git_logins
        .iter()
        .map(|(n, i)| Login {
            name: n.clone(),
            identity: i.clone(),
            saved: true,
            gh_user: gh_user(i),
            spaces: Vec::new(),
        })
        .collect();
    for s in &cfg.spaces {
        let Some(i) = s.git_identity.as_ref().filter(|i| !i.is_empty()) else {
            continue;
        };
        let who = (s.id.clone(), s.display_name().to_string());
        match v.iter_mut().find(|l| same(&l.identity, i)) {
            Some(l) => l.spaces.push(who),
            None => v.push(Login {
                name: format!("{}'s", s.display_name()),
                identity: i.clone(),
                saved: false,
                gh_user: gh_user(i),
                spaces: vec![who],
            }),
        }
    }
    v
}

/// The spaces with no login of their own (they use this PC's git identity and login).
pub fn spaces_without(cfg: &Config) -> Vec<(String, String)> {
    cfg.spaces
        .iter()
        .filter(|s| s.git_identity.as_ref().is_none_or(|i| i.is_empty()))
        .map(|s| (s.id.clone(), s.display_name().to_string()))
        .collect()
}

/// This PC's own git name and email (`git config --global`), what spaces without a login use.
pub fn pc_identity() -> (Option<String>, Option<String>) {
    let get = |k: &str| {
        let mut c = std::process::Command::new("git");
        c.args(["config", "--global", k]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(crate::util::CREATE_NO_WINDOW);
        }
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    (get("user.name"), get("user.email"))
}

/// The GitHub user signed in to this PC's own GitHub CLI (the folder `gh` uses by default).
pub fn default_gh_user() -> Option<String> {
    let dir = std::env::var_os("GH_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("GitHub CLI")))?;
    gh_login(&dir)
}

/// Where a new GitHub CLI login's folder goes: `~\.gh-<name>` (`~` is this PC's home, so the
/// same config works on every PC).
pub fn new_gh_dir(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    crate::util::in_home(&format!(
        ".gh-{}",
        if clean.is_empty() { "login" } else { &clean }
    ))
}

/// Open a terminal window that signs in to GitHub for the folder `dir` (`gh auth login` with
/// `GH_CONFIG_DIR` set). You type your login there; AgentDeck never sees it.
pub fn open_gh_login(dir: &str) -> Result<()> {
    let dir = expand(dir);
    let _ = std::fs::create_dir_all(&dir);
    let script = format!(
        "$env:GH_CONFIG_DIR='{}'; gh auth login --git-protocol https",
        dir.replace('\'', "''")
    );
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("cmd")
            .args([
                "/c",
                "start",
                "AgentDeck GitHub login",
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
        anyhow::bail!("signing in from here is for Windows")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Space;

    fn id(name: &str, gh: Option<&str>) -> GitIdentity {
        GitIdentity {
            name: Some(name.into()),
            email: Some(format!("{}@example.com", name.to_lowercase())),
            gh_config: gh.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn lists_saved_and_used_logins() {
        let mut cfg = Config::default();
        cfg.git_logins
            .insert("work".into(), id("Work", Some("~\\.gh-work")));
        let space = |sid: &str, i: Option<GitIdentity>| Space {
            id: sid.into(),
            git_identity: i,
            ..Default::default()
        };
        cfg.spaces = vec![
            space("a", Some(id("Work", Some("~\\.gh-work")))),
            space("b", Some(id("Home", None))),
            space("c", None),
        ];
        let v = all(&cfg);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].name, "work");
        assert!(v[0].saved);
        assert_eq!(v[0].spaces, vec![("a".to_string(), "a".to_string())]);
        assert_eq!(v[1].name, "b's");
        assert!(!v[1].saved);
        assert_eq!(
            spaces_without(&cfg),
            vec![("c".to_string(), "c".to_string())]
        );
        assert_eq!(new_gh_dir("My Work!"), crate::util::in_home(".gh-my-work"));
    }
}
