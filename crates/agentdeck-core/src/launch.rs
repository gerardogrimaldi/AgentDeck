//! Turning a pane into something runnable, and opening panes in Windows Terminal.

use crate::model::*;
use crate::util::expand;
use crate::validate::resolve_dep;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Everything needed to run one pane.
#[derive(Debug, Clone, Serialize)]
pub struct LaunchSpec {
    pub target: String,
    pub title: String,
    pub color: Option<String>,
    pub cwd: PathBuf,
    /// Plain env (profile merged with pane env). Never contains secrets.
    pub env: BTreeMap<String, String>,
    /// env name → credential name (read at exec time, never shown).
    pub secret_env: BTreeMap<String, String>,
    pub argv: Vec<String>,
    pub open_in: OpenIn,
}

pub fn resolve(cfg: &Config, space_id: &str, pane_id: &str) -> Result<LaunchSpec> {
    let space = cfg
        .space(space_id)
        .with_context(|| format!("no space '{space_id}'"))?;
    let pane = space
        .pane(pane_id)
        .with_context(|| format!("no pane '{pane_id}' in space '{space_id}'"))?;

    let cwd_raw = pane
        .cwd
        .clone()
        .or_else(|| space.folder.clone())
        .unwrap_or_else(|| "~".to_string());
    let mut cwd = PathBuf::from(expand(&cwd_raw));
    // over SSH or in a container the folder lives elsewhere: start in the home folder
    if pane
        .remote
        .as_ref()
        .is_some_and(|r| r.ssh.is_some() || r.docker.is_some())
        && !cwd.is_dir()
    {
        cwd = PathBuf::from(expand("~"));
    }

    // from the widest to the narrowest, the later one winning: the space's account, the space's
    // git identity, the pane's own profile, the pane's own variables
    let mut env = BTreeMap::new();
    // which console this is (`space/pane`): its agents' AgentDeck tools keep to its space
    env.insert(
        "AGENTDECK_CONSOLE".to_string(),
        format!("{space_id}/{pane_id}"),
    );
    let apply_profile = |env: &mut BTreeMap<String, String>, pr: &str| -> Result<()> {
        let vars = cfg
            .profiles
            .get(pr)
            .with_context(|| format!("no profile '{pr}'"))?;
        for (k, v) in vars {
            env.insert(k.clone(), expand(v));
        }
        Ok(())
    };
    if let Some(pr) = &space.profile {
        apply_profile(&mut env, pr)?;
    }
    if let Some(i) = &space.git_identity {
        env.extend(git_env(i));
    }
    match pane.profile.as_deref() {
        // "": this PC's own login, whatever account the space has
        Some("") => {
            env.remove(crate::accounts::CLAUDE_VAR);
            env.remove(crate::accounts::CODEX_VAR);
        }
        Some(pr) => apply_profile(&mut env, pr)?,
        None => {}
    }
    for (k, v) in &pane.env {
        env.insert(k.clone(), expand(v));
    }
    if let Some(d) = env.get("CLAUDE_CONFIG_DIR") {
        crate::discover::register_claude_dir(Path::new(d));
    }
    let secret_env = pane
        .env_from
        .iter()
        .map(|(k, v)| (k.clone(), v.trim_start_matches("secret:").to_string()))
        .collect();

    // a session that outlives the connection is named after its place, so two panes never share one
    let mut named;
    let pane = match &pane.remote {
        Some(r) if r.persist => {
            named = pane.clone();
            if let Some(r) = &mut named.remote {
                r.session = r
                    .attach
                    .clone()
                    .unwrap_or_else(|| session_name(space_id, pane_id));
            }
            &named
        }
        _ => pane,
    };
    let argv = build_argv(cfg, pane)?;
    let title = format!("{} · {}", space.display_name(), pane.display_name());
    Ok(LaunchSpec {
        target: format!("{space_id}/{pane_id}"),
        title,
        color: pane.color.clone().or_else(|| space.color.clone()),
        cwd,
        env,
        secret_env,
        argv,
        // a browser pane lives in the window (there is no program to put in a terminal)
        open_in: if pane.kind == crate::model::PaneKind::Web {
            OpenIn::Embedded
        } else {
            // Windows Terminal is Windows': elsewhere (a config written on Windows) inside AgentDeck
            match pane.open_in.unwrap_or(cfg.settings.open_in) {
                OpenIn::WindowsTerminal if !cfg!(windows) => OpenIn::Embedded,
                o => o,
            }
        },
    })
}

/// What a terminal of a space that is none of its panes runs with: the space's account and git
/// identity. `target` is the name the console goes by.
pub fn space_env(cfg: &Config, space_id: &str, target: &str) -> Result<BTreeMap<String, String>> {
    let mut cfg = cfg.clone();
    let space = cfg
        .space_mut(space_id)
        .with_context(|| format!("no space '{space_id}'"))?;
    // resolved as a plain console pane would be, so the two can't come apart
    space.panes.push(crate::model::Pane {
        id: "-temporary".into(),
        ..Default::default()
    });
    let mut env = resolve(&cfg, space_id, "-temporary")?.env;
    env.insert("AGENTDECK_CONSOLE".into(), target.into());
    Ok(env)
}

/// The environment that makes git and the GitHub CLI act as this identity.
pub fn git_env(i: &GitIdentity) -> BTreeMap<String, String> {
    let mut e = BTreeMap::new();
    fn set(o: &Option<String>) -> Option<&str> {
        o.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }
    if let Some(n) = set(&i.name) {
        e.insert("GIT_AUTHOR_NAME".into(), n.into());
        e.insert("GIT_COMMITTER_NAME".into(), n.into());
    }
    if let Some(m) = set(&i.email) {
        e.insert("GIT_AUTHOR_EMAIL".into(), m.into());
        e.insert("GIT_COMMITTER_EMAIL".into(), m.into());
    }
    if let Some(k) = set(&i.ssh_key) {
        // git runs this through sh: forward slashes and quotes keep a Windows path whole
        let key = expand(k).replace('\\', "/");
        e.insert(
            "GIT_SSH_COMMAND".into(),
            format!("ssh -i \"{key}\" -o IdentitiesOnly=yes"),
        );
    }
    if let Some(d) = set(&i.gh_config) {
        e.insert("GH_CONFIG_DIR".into(), expand(d));
        // git config the environment already carries keeps its places
        let first = std::env::var("GIT_CONFIG_COUNT")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let user = crate::accounts::gh_login(Path::new(&expand(d)));
        github_as_gh(&mut e, first, user.as_deref());
    }
    e
}

/// `git push` to github.com (in a console as well as the window's buttons) uses the account
/// GH_CONFIG_DIR is signed in to, through git config given in the environment (`GIT_CONFIG_*`,
/// read last): Windows' saved login is left out for github.com only, and the helper gives the user
/// itself, so a `user@` in the remote's address or a `credential.username` setting can't ask for
/// another account.
///
/// The account is named to `gh`: without a name it hands out its main account's login whatever
/// the folder says. Not signed in there: no helper at all, so git asks and never pushes as
/// somebody else.
fn github_as_gh(e: &mut BTreeMap<String, String>, first: usize, user: Option<&str>) {
    const KEY: &str = "credential.https://github.com.helper";
    // the empty one first: it clears the helpers configured before
    let mut values = vec![String::new()];
    // (the name goes into a shell line: only what GitHub names can be)
    if let Some(u) = user.filter(|u| {
        !u.is_empty()
            && u.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }) {
        values.push(format!(
            "!f() {{ test \"$1\" = get || return 0; \
             t=$(gh auth token -h github.com -u {u}) || return 0; \
             echo username=x-access-token; echo \"password=$t\"; }}; f"
        ));
    }
    let count = first + values.len();
    for (n, value) in values.into_iter().enumerate() {
        e.insert(format!("GIT_CONFIG_KEY_{}", first + n), KEY.into());
        e.insert(format!("GIT_CONFIG_VALUE_{}", first + n), value);
    }
    e.insert("GIT_CONFIG_COUNT".into(), count.to_string());
}

/// The tmux session of a pane that outlives its connection: `agentdeck-<space>-<pane>`.
pub fn session_name(space: &str, pane: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect()
    };
    format!("agentdeck-{}-{}", clean(space), clean(pane))
}

pub fn build_argv(cfg: &Config, pane: &Pane) -> Result<Vec<String>> {
    match &pane.remote {
        Some(r) => {
            let inner = if pane.agent.is_none() && pane.command.is_none() {
                Vec::new() // a console: the remote login shell
            } else {
                local_argv(cfg, pane)?
            };
            Ok(remote_argv(r, &inner))
        }
        None => local_argv(cfg, pane),
    }
}

/// Wrap a command so it runs over SSH, in WSL or in a Docker container. Empty `inner` = an
/// interactive shell.
pub fn remote_argv(r: &Remote, inner: &[String]) -> Vec<String> {
    if let Some(c) = &r.docker {
        let mut v: Vec<String> = vec!["docker".into(), "exec".into(), "-it".into()];
        if let Some(d) = r.dir.as_deref().filter(|d| !d.is_empty()) {
            v.extend(["-w".into(), d.to_string()]);
        }
        v.push(c.clone());
        if inner.is_empty() {
            // many images have no bash
            v.extend([
                "sh".into(),
                "-c".into(),
                "if command -v bash >/dev/null; then exec bash -l; else exec sh -l; fi".into(),
            ]);
        } else {
            v.extend(inner.iter().cloned());
        }
        return v;
    }
    if let Some(host) = &r.ssh {
        let mut v: Vec<String> = vec!["ssh".into(), "-t".into()];
        if r.persist {
            // a link that went quiet ends ssh within about a minute, so it can reconnect
            v.extend([
                "-o".into(),
                "ServerAliveInterval=15".into(),
                "-o".into(),
                "ServerAliveCountMax=3".into(),
                // a try at a host that can't be reached ends soon (the next try comes sooner)
                "-o".into(),
                "ConnectTimeout=10".into(),
            ]);
        }
        if let Some(p) = r.port {
            v.extend(["-p".into(), p.to_string()]);
        }
        if let Some(i) = &r.identity {
            v.extend(["-i".into(), expand(i)]);
        }
        v.push(host.clone());
        let run = if inner.is_empty() {
            "exec \"$SHELL\" -l".to_string()
        } else {
            inner
                .iter()
                .map(|a| sh_quote(a))
                .collect::<Vec<_>>()
                .join(" ")
        };
        if r.persist {
            // tmux attaches to the session if it is there, else starts it (running the command, or the
            // login shell); its status bar is off, the window has its own tabs
            let name = if r.session.is_empty() {
                "agentdeck"
            } else {
                r.session.as_str()
            };
            let start = if inner.is_empty() {
                String::new()
            } else {
                format!(" {}", sh_quote(&run))
            };
            // a session the person made keeps its own status bar, and one that ended is not
            // replaced by an empty one of the same name (`=`: this name, not one it starts)
            let tmux = match &r.attach {
                Some(_) => format!("tmux attach-session -t {}", sh_quote(&format!("={name}"))),
                None => format!(
                    "tmux new-session -A -s {}{start} \\; set-option status off",
                    sh_quote(name)
                ),
            };
            v.push(match r.dir.as_deref().filter(|d| !d.is_empty()) {
                Some(d) => format!("cd {} && {tmux}", sh_dir(d)),
                None => tmux,
            });
            return v;
        }
        match r.dir.as_deref().filter(|d| !d.is_empty()) {
            Some(d) => v.push(format!("cd {} && {run}", sh_dir(d))),
            None if !inner.is_empty() => v.push(run),
            None => {}
        }
        return v;
    }
    let mut v: Vec<String> = vec!["wsl.exe".into()];
    if let Some(d) = r.wsl.as_deref().filter(|d| !d.is_empty()) {
        v.extend(["-d".into(), d.to_string()]);
    }
    if let Some(d) = r.dir.as_deref().filter(|d| !d.is_empty()) {
        v.extend(["--cd".into(), d.to_string()]);
    }
    if !inner.is_empty() {
        v.push("--".into());
        v.extend(inner.iter().cloned());
    }
    v
}

/// Quote one argument for a POSIX shell.
fn sh_quote(a: &str) -> String {
    // (a leading `=` is quoted too: zsh reads `=name` as the path of a program)
    if !a.is_empty()
        && !a.starts_with('=')
        && a.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c))
    {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "'\\''"))
    }
}

/// A remote folder for `cd`: `~` stays unquoted so the remote shell expands it.
fn sh_dir(d: &str) -> String {
    match d.strip_prefix("~/") {
        Some(rest) => format!("~/{}", sh_quote(rest)),
        None if d == "~" => "~".into(),
        None => sh_quote(d),
    }
}

/// `ssh -N -L` for a forward. It stops when the port cannot be taken or the connection goes quiet
/// (ServerAlive), so a restart policy brings it back.
pub fn forward_argv(f: &Forward) -> Result<Vec<String>> {
    let (host, port) = f
        .target()
        .with_context(|| format!("'{}' is not a host:port to reach", f.remote))?;
    let mut v: Vec<String> = vec![
        "ssh".into(),
        "-N".into(),
        "-L".into(),
        format!("127.0.0.1:{}:{host}:{port}", f.local),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),
        "-o".into(),
        "ServerAliveInterval=15".into(),
        "-o".into(),
        "ServerAliveCountMax=3".into(),
        "-o".into(),
        "ConnectTimeout=10".into(),
    ];
    if let Some(p) = f.port {
        v.extend(["-p".into(), p.to_string()]);
    }
    if let Some(i) = f.identity.as_deref().filter(|i| !i.trim().is_empty()) {
        v.extend(["-i".into(), expand(i)]);
    }
    v.push(f.ssh.clone());
    Ok(v)
}

fn local_argv(cfg: &Config, pane: &Pane) -> Result<Vec<String>> {
    if let Some(f) = &pane.forward {
        return forward_argv(f);
    }
    if let Some(a) = &pane.agent {
        let mut v: Vec<String> = Vec::new();
        let prog = |default: &str| {
            a.program
                .as_deref()
                .map(expand)
                .unwrap_or_else(|| default.to_string())
        };
        match a.kind {
            AgentKind::Claude => {
                v.push(prog("claude"));
                if let Some(m) = &a.model {
                    v.extend(["--model".into(), m.clone()]);
                }
                v.extend(a.flags.iter().cloned());
                if let Some(r) = &a.resume {
                    v.extend(["--resume".into(), r.clone()]);
                }
            }
            AgentKind::Codex => {
                v.push(prog("codex"));
                if let Some(r) = &a.resume {
                    v.extend(["resume".into(), r.clone()]);
                }
                if let Some(m) = &a.model {
                    v.extend(["--model".into(), m.clone()]);
                }
                v.extend(a.flags.iter().cloned());
            }
            AgentKind::OllamaClaude => {
                let m = a.model.as_deref().context("ollama-claude needs a model")?;
                v.extend([
                    prog("ollama"),
                    "launch".into(),
                    "claude".into(),
                    "--model".into(),
                    m.into(),
                ]);
                let mut rest: Vec<String> = a.flags.clone();
                if let Some(r) = &a.resume {
                    rest.extend(["--resume".into(), r.clone()]);
                }
                if !rest.is_empty() {
                    v.push("--".into());
                    v.extend(rest);
                }
            }
            AgentKind::Custom => {
                v = pane.command.clone().context("custom agent needs command")?;
            }
        }
        return Ok(v);
    }
    if let Some(c) = &pane.command {
        return Ok(c.iter().map(|s| expand(s)).collect());
    }
    // a browser pane runs nothing (its tab is the window's)
    if pane.kind == PaneKind::Web {
        return Ok(Vec::new());
    }
    if pane.kind != PaneKind::Console {
        bail!("pane '{}' has no command or agent", pane.id);
    }
    Ok(shell_argv(&cfg.settings.default_shell))
}

pub fn shell_argv(shell: &str) -> Vec<String> {
    // off Windows there's no Windows PowerShell or cmd (a config written on Windows): the login
    // shell instead; pwsh is kept, it exists on Linux and macOS too
    let shell = if !cfg!(windows) && matches!(shell, "powershell" | "cmd") {
        "login"
    } else {
        shell
    };
    match shell {
        "login" => {
            let sh = std::env::var("SHELL")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "/bin/sh".into());
            vec![sh, "-l".into()]
        }
        "powershell" => vec!["powershell".into(), "-NoLogo".into()],
        "pwsh" => vec!["pwsh".into(), "-NoLogo".into()],
        "cmd" => vec!["cmd".into()],
        "bash" => vec!["bash".into(), "--login".into(), "-i".into()],
        other => vec![expand(other)],
    }
}

/// Panes to start for a target, in dependency order.
/// For a whole space: all panes, or only autostart ones.
pub fn plan_start(
    cfg: &Config,
    target: &Target,
    autostart_only: bool,
    with_deps: bool,
) -> Result<Vec<(String, String)>> {
    let space = cfg
        .space(&target.space)
        .with_context(|| format!("no space '{}'", target.space))?;
    let roots: Vec<(String, String)> = match &target.pane {
        Some(p) => {
            space
                .pane(p)
                .with_context(|| format!("no pane '{p}' in space '{}'", space.id))?;
            vec![(space.id.clone(), p.clone())]
        }
        None => space
            .panes
            .iter()
            .filter(|p| !autostart_only || p.startup.autostart)
            .map(|p| (space.id.clone(), p.id.clone()))
            .collect(),
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn visit(
        cfg: &Config,
        n: (String, String),
        with_deps: bool,
        seen: &mut HashSet<(String, String)>,
        out: &mut Vec<(String, String)>,
    ) {
        if !seen.insert(n.clone()) {
            return;
        }
        if with_deps {
            if let Some(p) = cfg.space(&n.0).and_then(|s| s.pane(&n.1)) {
                for d in &p.startup.depends_on {
                    if let Some(dep) = resolve_dep(cfg, &n.0, d) {
                        visit(cfg, dep, with_deps, seen, out);
                    }
                }
            }
        }
        out.push(n);
    }
    for r in roots {
        visit(cfg, r, with_deps, &mut seen, &mut out);
    }
    Ok(out)
}

/// Arguments for `wt.exe`: one window per space, one colored tab per pane, each tab running
/// `<exe> exec-pane <space>/<pane>` (the supervisor sets env, waits for deps, restarts).
pub fn wt_args(window: &str, specs: &[LaunchSpec], exe: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec!["-w".into(), window.into()];
    for (i, s) in specs.iter().enumerate() {
        if i > 0 {
            a.push(";".into());
        }
        a.push("new-tab".into());
        a.extend(["--title".into(), s.title.replace(';', ",")]);
        a.push("--suppressApplicationTitle".into());
        if let Some(c) = &s.color {
            a.extend(["--tabColor".into(), c.chars().take(7).collect()]);
        }
        a.extend(["-d".into(), s.cwd.display().to_string()]);
        a.extend([
            exe.display().to_string(),
            "exec-pane".into(),
            s.target.clone(),
        ]);
    }
    a
}

/// One Windows Terminal window to open: a space and its tabs.
#[derive(Debug, Clone, Serialize)]
pub struct WindowPlan {
    pub space: String,
    pub panes: Vec<String>,
    pub wt_args: Vec<String>,
    #[serde(skip)]
    pub specs: Vec<LaunchSpec>,
}

/// Plan (and unless `dry_run`, open) a target in Windows Terminal: one window per space,
/// dependencies first. Panes listed in `skip` (already running) are left out.
/// `exe` is the `agentdeck` CLI that runs `exec-pane` inside each tab.
pub fn start(
    cfg: &Config,
    target: &Target,
    autostart_only: bool,
    with_deps: bool,
    skip: &HashSet<String>,
    exe: &Path,
    dry_run: bool,
) -> Result<Vec<WindowPlan>> {
    let order = plan_start(cfg, target, autostart_only, with_deps)?;
    let mut windows: Vec<WindowPlan> = Vec::new();
    for (s, p) in order {
        let spec = resolve(cfg, &s, &p)?;
        // browser panes are the window's: none in Windows Terminal
        let web = cfg
            .space(&s)
            .and_then(|sp| sp.pane(&p))
            .is_some_and(|pn| pn.kind == crate::model::PaneKind::Web);
        if skip.contains(&spec.target) || web {
            continue;
        }
        match windows.iter_mut().find(|w| w.space == s) {
            Some(w) => w.specs.push(spec),
            None => windows.push(WindowPlan {
                space: s,
                panes: vec![],
                wt_args: vec![],
                specs: vec![spec],
            }),
        }
    }
    for w in &mut windows {
        w.panes = w.specs.iter().map(|s| s.target.clone()).collect();
        w.wt_args = wt_args(&format!("agentdeck-{}", w.space), &w.specs, exe);
        if !dry_run {
            std::process::Command::new("wt")
                .args(&w.wt_args)
                .spawn()
                .context("starting Windows Terminal (wt.exe)")?;
        }
    }
    Ok(windows)
}

/// The `agentdeck` CLI: next to the current program, else on PATH.
pub fn cli_exe() -> Option<PathBuf> {
    if let Ok(me) = crate::util::current_exe() {
        if me.file_stem().and_then(|s| s.to_str()) == Some("agentdeck") {
            return Some(me);
        }
        if let Some(dir) = me.parent() {
            let c = dir.join(crate::util::CLI_EXE);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    which("agentdeck", Path::new("."))
}

/// Find a program on PATH the way cmd does (PATHEXT), so `npm` finds `npm.cmd`. On Linux and
/// macOS programs have no extension: the file itself, if it can be run.
pub fn which(program: &str, cwd: &Path) -> Option<PathBuf> {
    let p = Path::new(program);
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .filter(|e| !e.is_empty())
        .map(|e| e.to_ascii_lowercase())
        .collect();
    let try_file = |base: &Path| -> Option<PathBuf> {
        if !cfg!(windows) {
            return runnable(base).then(|| base.to_path_buf());
        }
        if base.extension().is_some() && base.is_file() {
            return Some(base.to_path_buf());
        }
        for e in &exts {
            let c = PathBuf::from(format!("{}{}", base.display(), e));
            if c.is_file() {
                return Some(c);
            }
        }
        None
    };
    if p.is_absolute() || program.contains('\\') || program.contains('/') {
        let base = if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd.join(p)
        };
        return try_file(&base);
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        if let Some(f) = try_file(&dir.join(program)) {
            return Some(f);
        }
    }
    None
}

/// A file that can be run: on Unix, one with an execute bit; on Windows, any file.
pub fn runnable(f: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        f.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_can_use_this_pcs_login_under_a_space_with_an_account() {
        let cfg: Config = toml::from_str(
            r#"
            [profiles.other]
            CLAUDE_CONFIG_DIR = "/x/.claude-other"
            [[spaces]]
            id = "a"
            profile = "other"
            [[spaces.panes]]
            id = "same"
            [[spaces.panes]]
            id = "own"
            profile = ""
            "#,
        )
        .unwrap();
        let dir = |pane| {
            let spec = resolve(&cfg, "a", pane).unwrap();
            spec.env.get("CLAUDE_CONFIG_DIR").cloned()
        };
        assert!(dir("same").is_some());
        assert_eq!(dir("own"), None);
        assert!(crate::validate::validate(&cfg).is_empty());
    }

    #[test]
    fn attaching_leaves_the_session_as_it_is() {
        let r = Remote {
            ssh: Some("me@host".into()),
            persist: true,
            attach: Some("my work".into()),
            session: "my work".into(),
            ..Default::default()
        };
        let a = remote_argv(&r, &[]);
        assert_eq!(a.last().unwrap(), "tmux attach-session -t '=my work'");
        assert_eq!(sh_quote("=work"), "'=work'");
    }

    #[cfg(unix)]
    #[test]
    fn finds_programs_without_an_extension() {
        let sh = which("sh", Path::new("/")).expect("sh is on PATH");
        assert!(sh.ends_with("sh"), "{}", sh.display());
        assert!(which("no-such-program-xyz", Path::new("/")).is_none());
    }

    #[test]
    fn a_terminal_of_no_pane_gets_the_spaces_account() {
        let mut c = cfg();
        c.spaces[0].profile = Some("personal".into());
        let id = c.spaces[0].id.clone();
        let env = space_env(&c, &id, "x/tmp-1").unwrap();
        assert!(env.contains_key("CLAUDE_CONFIG_DIR"), "{env:?}");
        assert_eq!(env["AGENTDECK_CONSOLE"], "x/tmp-1");
    }

    fn cfg() -> Config {
        toml::from_str(
            r##"
            [profiles.personal]
            CLAUDE_CONFIG_DIR = "C:\\cfg"

            [[spaces]]
            id = "g"
            name = "Game"
            color = "#112233"
            folder = "C:\\proj"

            [[spaces.panes]]
            id = "db"
            command = ["db"]
            kind = "server"

            [[spaces.panes]]
            id = "api"
            kind = "server"
            command = ["npm", "start"]
            startup = { autostart = true, depends_on = ["db"] }

            [[spaces.panes]]
            id = "ai"
            kind = "agent"
            profile = "personal"
            agent = { kind = "claude", resume = "abc", flags = ["--bare"] }

            [[spaces.panes]]
            id = "local"
            kind = "agent"
            agent = { kind = "ollama-claude", model = "m:4bit", flags = ["--bare"], resume = "x" }
        "##,
        )
        .unwrap()
    }

    #[test]
    fn remote_panes() {
        let ssh = Remote {
            ssh: Some("box".into()),
            port: Some(2222),
            dir: Some("~/my app".into()),
            ..Default::default()
        };
        assert_eq!(
            remote_argv(&ssh, &[]),
            [
                "ssh",
                "-t",
                "-p",
                "2222",
                "box",
                "cd ~/'my app' && exec \"$SHELL\" -l"
            ]
        );
        assert_eq!(
            remote_argv(&ssh, &["claude".into(), "--resume".into(), "a b".into()]),
            [
                "ssh",
                "-t",
                "-p",
                "2222",
                "box",
                "cd ~/'my app' && claude --resume 'a b'"
            ]
        );
        let plain = Remote {
            ssh: Some("me@host".into()),
            ..Default::default()
        };
        assert_eq!(remote_argv(&plain, &[]), ["ssh", "-t", "me@host"]);
        let wsl = Remote {
            wsl: Some("Ubuntu".into()),
            ..Default::default()
        };
        assert_eq!(
            remote_argv(&wsl, &["npm".into(), "run".into(), "dev".into()]),
            ["wsl.exe", "-d", "Ubuntu", "--", "npm", "run", "dev"]
        );
        let box_ = Remote {
            docker: Some("web".into()),
            dir: Some("/app".into()),
            ..Default::default()
        };
        assert_eq!(
            remote_argv(&box_, &["npm".into(), "test".into()]),
            ["docker", "exec", "-it", "-w", "/app", "web", "npm", "test"]
        );
        assert_eq!(
            remote_argv(&box_, &[])[..6],
            ["docker", "exec", "-it", "-w", "/app", "web"]
        );
        assert_eq!(box_.label(), "docker web");
        assert_eq!(
            remote_argv(
                &Remote {
                    wsl: Some(String::new()),
                    ..Default::default()
                },
                &[]
            ),
            ["wsl.exe"]
        );
    }

    #[test]
    fn argv_presets() {
        let c = cfg();
        let s = resolve(&c, "g", "ai").unwrap();
        assert_eq!(s.argv, ["claude", "--bare", "--resume", "abc"]);
        assert_eq!(s.env["CLAUDE_CONFIG_DIR"], "C:\\cfg");
        assert_eq!(s.cwd, PathBuf::from("C:\\proj"));
        assert_eq!(s.title, "Game · ai");
        let l = resolve(&c, "g", "local").unwrap();
        assert_eq!(
            l.argv,
            ["ollama", "launch", "claude", "--model", "m:4bit", "--", "--bare", "--resume", "x"]
        );
    }

    #[test]
    fn start_order_includes_deps() {
        let c = cfg();
        let t: Target = "g".parse().unwrap();
        let all = plan_start(&c, &t, true, true).unwrap();
        assert_eq!(
            all,
            vec![("g".into(), "db".into()), ("g".into(), "api".into())]
        );
        let one = plan_start(&c, &"g/api".parse().unwrap(), false, false).unwrap();
        assert_eq!(one, vec![("g".into(), "api".into())]);
    }

    #[test]
    fn wt_arguments() {
        let c = cfg();
        let specs = vec![
            resolve(&c, "g", "db").unwrap(),
            resolve(&c, "g", "api").unwrap(),
        ];
        let a = wt_args("agentdeck-g", &specs, Path::new("C:\\bin\\agentdeck.exe"));
        assert_eq!(&a[..3], ["-w", "agentdeck-g", "new-tab"]);
        assert!(a.contains(&";".to_string()));
        assert!(a.contains(&"g/api".to_string()));
        assert!(a.contains(&"#112233".to_string()));
    }
    fn accounts() -> Config {
        crate::store::parse_and_validate(
            r##"
            [profiles.work]
            CLAUDE_CONFIG_DIR = "C:\\acct\\work-claude"
            CODEX_HOME = "C:\\acct\\work-codex"

            [profiles.side]
            CLAUDE_CONFIG_DIR = "C:\\acct\\side-claude"

            [[spaces]]
            id = "w"
            folder = "C:\\proj"
            profile = "work"
            git_identity = { name = "Work Me", email = "me@work.example", ssh_key = "C:\\keys\\work key", gh_config = "C:\\gh\\work" }

            [[spaces.panes]]
            id = "claude"
            kind = "agent"
            agent = { kind = "claude" }

            [[spaces.panes]]
            id = "codex"
            kind = "agent"
            agent = { kind = "codex" }

            [[spaces.panes]]
            id = "other"
            kind = "agent"
            profile = "side"
            agent = { kind = "claude" }

            [[spaces.panes]]
            id = "mine"
            kind = "server"
            command = ["x"]
            env = { GIT_AUTHOR_NAME = "Someone Else" }

            [[spaces]]
            id = "p"
            folder = "C:\\proj2"

            [[spaces.panes]]
            id = "claude"
            kind = "agent"
            agent = { kind = "claude" }
        "##,
        )
        .unwrap()
    }

    #[test]
    fn a_space_account_is_the_default_of_all_its_panes() {
        let c = accounts();
        for pane in ["claude", "codex"] {
            let s = resolve(&c, "w", pane).unwrap();
            assert_eq!(
                s.env["CLAUDE_CONFIG_DIR"], "C:\\acct\\work-claude",
                "{pane}"
            );
            assert_eq!(s.env["CODEX_HOME"], "C:\\acct\\work-codex", "{pane}");
        }
        // a pane's own profile wins where it sets the same variable, the rest still comes from the space
        let s = resolve(&c, "w", "other").unwrap();
        assert_eq!(s.env["CLAUDE_CONFIG_DIR"], "C:\\acct\\side-claude");
        assert_eq!(s.env["CODEX_HOME"], "C:\\acct\\work-codex");
        // a space with nothing set has none of it
        let s = resolve(&c, "p", "claude").unwrap();
        assert!(!s.env.contains_key("CLAUDE_CONFIG_DIR") && !s.env.contains_key("GIT_AUTHOR_NAME"));
    }

    #[test]
    fn a_space_git_identity_is_set_for_its_panes() {
        let c = accounts();
        let e = resolve(&c, "w", "claude").unwrap().env;
        assert_eq!(e["GIT_AUTHOR_NAME"], "Work Me");
        assert_eq!(e["GIT_COMMITTER_NAME"], "Work Me");
        assert_eq!(e["GIT_AUTHOR_EMAIL"], "me@work.example");
        assert_eq!(e["GIT_COMMITTER_EMAIL"], "me@work.example");
        // the key path survives spaces and Windows separators inside the sh command git runs
        assert_eq!(
            e["GIT_SSH_COMMAND"],
            "ssh -i \"C:/keys/work key\" -o IdentitiesOnly=yes"
        );
        assert_eq!(e["GH_CONFIG_DIR"], "C:\\gh\\work");
        // a pane may still say otherwise
        let e = resolve(&c, "w", "mine").unwrap().env;
        assert_eq!(e["GIT_AUTHOR_NAME"], "Someone Else");
        assert_eq!(e["GIT_COMMITTER_NAME"], "Work Me");
    }

    #[test]
    fn only_what_is_set_in_a_git_identity_is_applied() {
        let e = git_env(&GitIdentity {
            email: Some(" a@b.co ".into()),
            name: Some("  ".into()),
            ..Default::default()
        });
        assert_eq!(e.len(), 2);
        assert_eq!(e["GIT_AUTHOR_EMAIL"], "a@b.co");
        assert!(git_env(&GitIdentity::default()).is_empty());
        assert!(GitIdentity::default().is_empty());
    }

    #[test]
    fn a_github_sign_in_is_also_what_git_pushes_with() {
        let mut e = BTreeMap::new();
        github_as_gh(&mut e, 2, Some("work-me"));
        assert_eq!(e["GIT_CONFIG_COUNT"], "4");
        assert_eq!(e["GIT_CONFIG_VALUE_2"], "");
        assert!(e["GIT_CONFIG_VALUE_3"].contains("gh auth token -h github.com -u work-me)"));
        // not signed in, or a name that isn't one: the saved logins are left out, nothing else
        for user in [None, Some("x; rm -rf /")] {
            let mut e = BTreeMap::new();
            github_as_gh(&mut e, 0, user);
            assert_eq!(e["GIT_CONFIG_COUNT"], "1");
            assert_eq!(e["GIT_CONFIG_VALUE_0"], "");
        }
    }

    #[test]
    fn a_profile_dir_outside_the_usual_names_is_remembered_for_session_lookups() {
        let dir = std::env::temp_dir().join(format!("agentdeck-acct-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("projects")).unwrap();
        let c = crate::store::parse_and_validate(&format!(
            "[profiles.x]\nCLAUDE_CONFIG_DIR = '{}'\n[[spaces]]\nid = \"s\"\nprofile = \"x\"\n[[spaces.panes]]\nid = \"c\"\nkind = \"agent\"\nagent = {{ kind = \"claude\" }}\n",
            dir.display()
        ))
        .unwrap();
        resolve(&c, "s", "c").unwrap();
        assert!(crate::discover::claude_dirs().contains(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_accounts_are_refused() {
        let bad = |extra: &str| {
            crate::store::parse_and_validate(&format!("[[spaces]]\nid = \"s\"\n{extra}\n"))
        };
        assert!(bad("profile = \"nope\"").is_err());
        assert!(bad("git_identity = { email = \"not an email\" }").is_err());
        assert!(bad("git_identity = { email = \"a@b\" }").is_err());
        assert!(bad("git_identity = { name = \"a\\nb\" }").is_err());
        assert!(bad("git_identity = { name = \"A\", email = \"a@b.co\" }").is_ok());
    }

    fn fwd(extra: &str) -> Config {
        crate::store::parse_and_validate(&format!(
            "[[spaces]]\nid = \"s\"\nfolder = 'C:\\p'\n[[spaces.panes]]\nid = \"fwd-5173\"\nkind = \"server\"\n[spaces.panes.forward]\nssh = \"dev@vps.example\"\nlocal = 5173\nremote = \"localhost:5173\"\n{extra}"
        ))
        .unwrap()
    }

    #[test]
    fn a_port_forward_runs_ssh_with_the_right_ports_and_keeps_watch_of_the_link() {
        let c = fwd("");
        let s = resolve(&c, "s", "fwd-5173").unwrap();
        assert_eq!(
            s.argv,
            [
                "ssh",
                "-N",
                "-L",
                "127.0.0.1:5173:localhost:5173",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "ConnectTimeout=10",
                "dev@vps.example"
            ]
        );
        // another port on the other side, the ssh port and a key
        let c = fwd("port = 2222\nidentity = 'C:\\keys\\vps'\n");
        let mut c2 = c.clone();
        c2.spaces[0].panes[0].forward.as_mut().unwrap().remote = "3000".into();
        let a = resolve(&c2, "s", "fwd-5173").unwrap().argv;
        assert!(
            a.contains(&"127.0.0.1:5173:localhost:3000".to_string()),
            "{a:?}"
        );
        assert!(
            a.windows(2).any(|w| w == ["-p", "2222"])
                && a.windows(2).any(|w| w == ["-i", "C:\\keys\\vps"]),
            "{a:?}"
        );
        assert_eq!(
            a.last().unwrap(),
            "dev@vps.example",
            "the host is the last argument"
        );
    }

    #[test]
    fn what_a_forward_can_reach_is_read_carefully() {
        let f = |r: &str| Forward {
            ssh: "h".into(),
            local: 5000,
            remote: r.into(),
            ..Default::default()
        };
        assert_eq!(f("5173").target(), Some(("localhost".into(), 5173)));
        assert_eq!(
            f("db.internal:5432").target(),
            Some(("db.internal".into(), 5432))
        );
        assert_eq!(f("[::1]:80").target(), Some(("[::1]".into(), 80)));
        for bad in [
            "",
            "host:",
            ":80",
            "host:0",
            "host:99999",
            "-oProxyCommand=x:80",
            "a b:80",
            "host:port",
        ] {
            assert!(f(bad).target().is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_forward_pane_is_made_to_start_with_the_space_and_come_back() {
        let p = forward_pane(Forward {
            ssh: "dev@vps".into(),
            local: 8080,
            remote: "8080".into(),
            ..Default::default()
        });
        assert_eq!((p.id.as_str(), p.kind), ("fwd-8080", PaneKind::Server));
        assert!(p.startup.autostart && p.startup.restart == Restart::Always);
        assert_eq!(
            p.startup.ready.as_ref().and_then(|r| r.port),
            Some(8080),
            "ready when the port answers"
        );
    }

    #[test]
    fn bad_forwards_are_refused() {
        let bad = |change: &dyn Fn(&mut Config)| {
            let mut c = fwd("");
            change(&mut c);
            crate::validate::validate(&c).is_empty()
        };
        assert!(crate::validate::validate(&fwd("")).is_empty());
        assert!(
            !bad(&|c| c.spaces[0].panes[0].forward.as_mut().unwrap().ssh =
                "-oProxyCommand=evil".into()),
            "an option as the host"
        );
        assert!(!bad(&|c| c.spaces[0].panes[0]
            .forward
            .as_mut()
            .unwrap()
            .ssh = "a b".into()));
        assert!(
            !bad(&|c| c.spaces[0].panes[0].forward.as_mut().unwrap().local = 80),
            "ports below 1024"
        );
        assert!(!bad(&|c| c.spaces[0].panes[0]
            .forward
            .as_mut()
            .unwrap()
            .remote = "nonsense:".into()));
        assert!(
            !bad(&|c| c.spaces[0].panes[0].command = Some(vec!["x".into()])),
            "a command of its own too"
        );
        // two forwards on one port of this PC
        assert!(!bad(&|c| {
            let mut p = c.spaces[0].panes[0].clone();
            p.id = "other".into();
            c.spaces[0].panes.push(p);
        }));
    }

    #[test]
    fn an_ssh_pane_that_outlives_the_connection_runs_inside_tmux_and_reattaches() {
        let r = Remote {
            ssh: Some("dev@box".into()),
            persist: true,
            session: "agentdeck-web-claude".into(),
            ..Default::default()
        };
        // a shell: attach to the session or start it; keep-alives so a dead link ends ssh
        let a = remote_argv(&r, &[]);
        assert_eq!(
            &a[..8],
            [
                "ssh",
                "-t",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "ConnectTimeout=10"
            ]
        );
        assert_eq!(a[a.len() - 2], "dev@box");
        assert_eq!(
            a.last().unwrap(),
            "tmux new-session -A -s agentdeck-web-claude \\; set-option status off"
        );
        // a command: tmux starts it only when the session is new; the folder is entered first
        let r2 = Remote {
            dir: Some("~/app".into()),
            ..r.clone()
        };
        let a = remote_argv(&r2, &["claude".into(), "--resume".into(), "a b".into()]);
        let last = a.last().unwrap();
        assert!(
            last.starts_with("cd ~/app && tmux new-session -A -s agentdeck-web-claude '"),
            "{last}"
        );
        assert!(
            last.contains("claude --resume") && last.ends_with("; set-option status off"),
            "{last}"
        );
        // not persistent: as before, no tmux and no keep-alive options
        let plain = remote_argv(
            &Remote {
                ssh: Some("dev@box".into()),
                ..Default::default()
            },
            &[],
        );
        assert_eq!(plain, ["ssh", "-t", "dev@box"]);
    }

    #[test]
    fn the_session_of_a_pane_is_named_after_its_space_and_pane() {
        assert_eq!(session_name("web", "claude"), "agentdeck-web-claude");
        assert_eq!(session_name("my space!", "a/b"), "agentdeck-my-space--a-b");
        let c = crate::store::parse_and_validate(
            "[[spaces]]\nid = \"web\"\n[[spaces.panes]]\nid = \"box\"\nremote = { ssh = \"dev@box\", persist = true }\n[[spaces]]\nid = \"api\"\n[[spaces.panes]]\nid = \"box\"\nremote = { ssh = \"dev@box\", persist = true }\n",
        )
        .unwrap();
        let a = resolve(&c, "web", "box").unwrap().argv;
        let b = resolve(&c, "api", "box").unwrap().argv;
        assert!(a.last().unwrap().contains("agentdeck-web-box"), "{a:?}");
        assert!(
            b.last().unwrap().contains("agentdeck-api-box"),
            "two panes called box do not share a session"
        );
    }

    #[test]
    fn persist_is_for_ssh_only() {
        let bad = |remote: &str| {
            crate::store::parse_and_validate(&format!(
                "[[spaces]]\nid = \"s\"\n[[spaces.panes]]\nid = \"p\"\nremote = {{ {remote} }}\n"
            ))
            .is_ok()
        };
        assert!(bad("ssh = \"h\", persist = true"));
        assert!(!bad("docker = \"web\", persist = true"));
        assert!(!bad("wsl = \"Ubuntu\", persist = true"));
    }
}
