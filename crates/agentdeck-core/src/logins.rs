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

/// An account as the window's editor saves it: under `name`, used by exactly `spaces`.
#[derive(Debug, Clone, Default)]
pub struct Change {
    /// The saved name it had (renamed or taken out when saving).
    pub was: Option<String>,
    pub name: String,
    pub identity: GitIdentity,
    pub spaces: Vec<String>,
    /// The spaces that had it before: the ones not in `spaces` go back to this PC's own.
    pub had: Vec<String>,
}

/// Save an account (`delete`: forget it, and its spaces go back to this PC's own).
pub fn apply(cfg: &mut Config, c: &Change, delete: bool) {
    if let Some(w) = &c.was {
        cfg.git_logins.remove(w);
    }
    if !delete {
        cfg.git_logins.insert(c.name.clone(), c.identity.clone());
    }
    for s in &mut cfg.spaces {
        let wanted = !delete && c.spaces.contains(&s.id);
        if wanted {
            s.git_identity = Some(c.identity.for_space());
        } else if c.had.contains(&s.id) {
            s.git_identity = None;
        }
    }
}

/// The spaces with no login of their own (they use this PC's git identity and login).
pub fn spaces_without(cfg: &Config) -> Vec<(String, String)> {
    cfg.spaces
        .iter()
        .filter(|s| s.git_identity.as_ref().is_none_or(|i| i.is_empty()))
        .map(|s| (s.id.clone(), s.display_name().to_string()))
        .collect()
}

/// What git itself would do in `dir`, for a space that doesn't say: the name and email it would
/// commit with (the repo's, or a folder's `includeIf` file, or the global ones) and the account
/// it would push as.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InFolder {
    pub name: Option<String>,
    pub email: Option<String>,
    /// The account or "SSH": None when git would take whatever login is saved.
    pub push: Option<String>,
    /// Where it would push to, as said to a person: "GitHub", another server's name, or a
    /// folder. None: the repo has no remote.
    pub server: Option<String>,
    /// The folder is in a repository (else these are only git's general settings: a project
    /// inside it may have its own, by a folder rule).
    pub repo: bool,
}

pub fn in_folder(dir: &std::path::Path) -> InFolder {
    let git = |args: &[&str]| {
        let mut c = std::process::Command::new("git");
        c.arg("-C").arg(dir).args(args);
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
    let url = git(&["remote", "get-url", "--push", "origin"]);
    let push = match url.as_deref().map(url_account) {
        Some(Remote::Ssh) => Some("SSH".to_string()),
        Some(Remote::User(u)) => Some(u),
        _ => git(&[
            "config",
            "--get-urlmatch",
            "credential.username",
            url.as_deref().unwrap_or("https://github.com"),
        ]),
    };
    InFolder {
        repo: git(&["rev-parse", "--git-dir"]).is_some(),
        server: url.as_deref().map(server_name),
        name: git(&["config", "user.name"]),
        email: git(&["config", "user.email"]),
        push,
    }
}

/// The server in a remote's address, without the user or password it may carry.
fn server_name(url: &str) -> String {
    let host = match url.split_once("://") {
        Some(("file", _)) => None,
        Some((_, rest)) => rest.split('/').next(),
        // "git@github.com:me/x.git"; a path ("C:/x", "../x") has no user before a colon
        None => url
            .split_once(':')
            .map(|(before, _)| before)
            .filter(|b| b.contains('@')),
    };
    let host = host.map(|h| h.rsplit('@').next().unwrap_or(h));
    let host = host.map(|h| h.split(':').next().unwrap_or(h));
    match host {
        Some("github.com" | "ssh.github.com") => "GitHub".to_string(),
        Some(h) if !h.is_empty() => h.to_string(),
        _ => "a folder".to_string(),
    }
}

#[derive(Debug, PartialEq)]
enum Remote {
    Ssh,
    User(String),
    Plain,
}

/// Who a remote's address names (never the password in it).
fn url_account(url: &str) -> Remote {
    match url.split_once("://") {
        Some(("ssh", _)) => Remote::Ssh,
        Some((_, rest)) => {
            let host = rest.split('/').next().unwrap_or("");
            match host.rsplit_once('@') {
                Some((user, _)) => Remote::User(user.split(':').next().unwrap_or("").to_string()),
                None => Remote::Plain,
            }
        }
        // "git@github.com:me/x.git"
        None if url.contains('@') && url.contains(':') => Remote::Ssh,
        None => Remote::Plain,
    }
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

    #[test]
    fn names_the_server_a_remote_is_on() {
        assert_eq!(server_name("https://github.com/me/x.git"), "GitHub");
        assert_eq!(server_name("git@github.com:me/x.git"), "GitHub");
        assert_eq!(
            server_name("https://me:secret@gitlab.example.com:8443/x"),
            "gitlab.example.com"
        );
        assert_eq!(server_name("ssh://git@host.example/x.git"), "host.example");
        assert_eq!(server_name("C:/repos/x.git"), "a folder");
        assert_eq!(server_name("../x.git"), "a folder");
        assert_eq!(server_name("file:///srv/x.git"), "a folder");
    }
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

#[cfg(test)]
mod remote_tests {
    use super::*;

    #[test]
    fn the_account_a_remote_names() {
        assert_eq!(
            url_account("https://me@github.com/a/b.git"),
            Remote::User("me".into())
        );
        assert_eq!(
            url_account("https://me:secret@github.com/a/b.git"),
            Remote::User("me".into())
        );
        assert_eq!(url_account("https://github.com/a/b.git"), Remote::Plain);
        assert_eq!(url_account("git@github.com:a/b.git"), Remote::Ssh);
        assert_eq!(url_account("ssh://git@host/a/b"), Remote::Ssh);
        assert_eq!(url_account("C:\\repos\\bare.git"), Remote::Plain);
    }
}

#[cfg(test)]
mod change_tests {
    use super::*;
    use crate::model::Space;

    #[test]
    fn an_edited_account_reaches_its_spaces_and_leaves_the_others() {
        let id = |e: &str| GitIdentity {
            email: Some(e.into()),
            ..Default::default()
        };
        let mut cfg = Config::default();
        for (s, i) in [
            ("a", Some("old@x")),
            ("b", Some("old@x")),
            ("c", Some("other@x")),
            ("d", None),
        ] {
            cfg.spaces.push(Space {
                id: s.into(),
                git_identity: i.map(id),
                ..Default::default()
            });
        }
        cfg.git_logins.insert("me".into(), id("old@x"));
        let mut change = Change {
            was: Some("me".into()),
            name: "personal".into(),
            identity: id("new@x"),
            spaces: vec!["a".into(), "d".into()],
            had: vec!["a".into(), "b".into()],
        };
        apply(&mut cfg, &change, false);
        let got = |c: &Config| -> Vec<Option<String>> {
            c.spaces
                .iter()
                .map(|s| s.git_identity.as_ref().and_then(|i| i.email.clone()))
                .collect()
        };
        let s = |e: &str| Some(e.to_string());
        assert_eq!(got(&cfg), [s("new@x"), None, s("other@x"), s("new@x")]);
        assert_eq!(cfg.git_logins.keys().collect::<Vec<_>>(), ["personal"]);
        change.was = Some("personal".into());
        change.had = change.spaces.clone();
        apply(&mut cfg, &change, true);
        assert_eq!(got(&cfg), [None, None, s("other@x"), None]);
        assert!(cfg.git_logins.is_empty());
    }
}
