//! Tasks: a space that is a git worktree of another space's repo, on a branch of its own, so
//! agents working on different things never edit the same files. Created next to the repo
//! (`<repo>-tasks/<name>`), shown nested under its space, merged back or discarded when done.

use crate::{Agent, AgentKind, Config, GitIdentity, Pane, PaneKind, Space, TaskInfo};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Run git in `dir`; its output (trimmed) or its error message.
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    git_as(dir, None, args)
}

/// The same as a space's git identity (author, SSH key, GitHub login): for what writes or sends.
fn git_as(dir: &Path, id: Option<&GitIdentity>, args: &[&str]) -> Result<String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args);
    // only looking: never take the index lock (a commit at the same moment would fail on it)
    c.env("GIT_OPTIONAL_LOCKS", "0");
    // never stop for a question nobody can answer from the window
    c.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(i) = id {
        c.envs(crate::launch::git_env(i));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW); // no console window
    }
    let out = c.output().context("running git (is Git installed?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let err = if err.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            err
        };
        bail!("git {}: {}", args.first().unwrap_or(&""), err);
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The folder of a space, expanded.
pub fn folder_of(s: &Space) -> Option<PathBuf> {
    s.folder
        .as_deref()
        .filter(|f| !f.is_empty())
        .map(|f| PathBuf::from(crate::util::expand(f)))
}

/// The top of the git repo the space's folder is in, if it is in one.
pub fn repo_root(s: &Space) -> Option<PathBuf> {
    let f = folder_of(s)?;
    git(&f, &["rev-parse", "--show-toplevel"])
        .ok()
        // git answers with forward slashes; Windows paths read better with its own
        .map(|p| {
            PathBuf::from(if cfg!(windows) {
                p.replace('/', "\\")
            } else {
                p
            })
        })
}

/// The branch checked out in `dir`.
pub fn current_branch(dir: &Path) -> Result<String> {
    git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
}

/// Local branches of the repo at `dir`, the current one first.
pub fn branches(dir: &Path) -> Vec<String> {
    let cur = current_branch(dir).unwrap_or_default();
    let mut v: Vec<String> = git(dir, &["branch", "--format=%(refname:short)"])
        .map(|o| o.lines().map(|l| l.trim().to_string()).collect())
        .unwrap_or_default();
    v.retain(|b| !b.is_empty() && *b != cur);
    if !cur.is_empty() && cur != "HEAD" {
        v.insert(0, cur);
    }
    v
}

/// A task name made safe for a branch, a folder and a space id: "Fix login!" → "fix-login".
pub fn slug(name: &str) -> String {
    // "Añadir botón" is anadir-boton, not a-adir-bot-n
    let plain: String = name
        .chars()
        .map(|c| match c.to_lowercase().next().unwrap_or(c) {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            _ => c,
        })
        .collect();
    crate::util::slugify(&plain)
}

/// Where to make a repository for a space that has none: its folder, else the folder of its first
/// pane that runs on this PC. None when there is no such folder, or when it is no place for a
/// repository (the home folder, a drive's top): a repository there would take in everything.
pub fn init_folder(space: &Space) -> Option<PathBuf> {
    let dir = folder_of(space).or_else(|| {
        space
            .panes
            .iter()
            .filter(|p| p.remote.is_none())
            .find_map(|p| crate::repos::pane_dir(space, p))
    })?;
    let home = dirs::home_dir();
    let too_wide = dir.parent().is_none() || home.as_deref() == Some(dir.as_path());
    (!too_wide).then_some(dir)
}

/// Make a git repository in `dir` (created if missing) with a first, empty commit: a task is a
/// worktree, and a worktree needs a commit to start from. Nothing in the folder is touched.
pub fn init_repo(dir: &Path) -> Result<()> {
    let home = dirs::home_dir();
    if dir.parent().is_none() || home.as_deref() == Some(dir) {
        bail!(
            "{} is too wide for one repository: pick a project folder",
            dir.display()
        );
    }
    if dir.join(".git").exists() {
        bail!("{} is a git repository already", dir.display());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    git(dir, &["init", "-q", "-b", "main"])?;
    let msg = "Start of the repository (made by AgentDeck)";
    // with the person's own git identity if they have one; else a placeholder, for this commit only
    if git(dir, &["commit", "-q", "--allow-empty", "-m", msg]).is_err() {
        git(
            dir,
            &[
                "-c",
                "user.name=AgentDeck",
                "-c",
                "user.email=agentdeck@localhost",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                msg,
            ],
        )?;
    }
    Ok(())
}

/// What to start in a new task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starter {
    Claude,
    Codex,
    /// Any other agent, run as its program.
    Other(crate::setup::NewAgent),
    Shell,
}

pub struct NewTask<'a> {
    pub parent: &'a str,
    pub name: &'a str,
    /// Branch to start from; empty = the repo's current branch.
    pub from: &'a str,
    pub starter: Starter,
    /// Also add a shell pane (always for Starter::Shell).
    pub shell: bool,
    /// The account (profile) the task's agents log in as; None = the one the repo's space uses.
    pub account: Option<&'a str>,
    /// Which repository, when the space has several: a repo's name (as `agentdeck task repos`
    /// lists) or the folder of one. None = the space's own repo.
    pub repo: Option<&'a str>,
}

/// The repository a task of `parent` is made in: the one asked for (a name among the repos
/// found for the space, or a repo's folder), else the space's own repo, else its only repo.
pub fn resolve_repo(parent: &Space, spec: Option<&str>) -> Result<PathBuf> {
    let found = crate::repos::find(parent);
    let list = |v: &[crate::repos::Repo]| {
        v.iter()
            .map(|r| r.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) {
        // by name: it must be one of the space's repos, and say which when two share a name
        let named: Vec<&crate::repos::Repo> = found
            .iter()
            .filter(|r| r.name.eq_ignore_ascii_case(spec))
            .collect();
        match named.len() {
            1 => return Ok(named[0].path.clone()),
            0 => {}
            _ => bail!(
                "{} has several repositories called '{spec}': give the folder of one ({})",
                parent.display_name(),
                named
                    .iter()
                    .map(|r| r.path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" | ")
            ),
        }
        // by folder: only one of the space's own repos (a task never reaches into another project)
        let p = PathBuf::from(crate::util::expand(spec));
        if let Some(r) = found.iter().find(|r| crate::repos::same_path(&r.path, &p)) {
            return Ok(r.path.clone());
        }
        bail!(
            "no repository '{spec}' in {}{}",
            parent.display_name(),
            if found.is_empty() {
                String::new()
            } else {
                format!(" (it has: {})", list(&found))
            }
        );
    }
    if let Some(own) = repo_root(parent) {
        return Ok(own);
    }
    match found.len() {
        0 => bail!(
            "no git repository found in {}'s folder or in its panes' folders",
            parent.display_name()
        ),
        1 => Ok(found[0].path.clone()),
        _ => bail!(
            "{} has several repositories ({}): say which one",
            parent.display_name(),
            list(&found)
        ),
    }
}

/// Where a task's worktree goes: beside the repo, `<repo>-tasks/<name>`.
pub fn worktree_dir(repo: &Path, name: &str) -> PathBuf {
    let base = repo
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".into());
    repo.parent()
        .unwrap_or(repo)
        .join(format!("{base}-tasks"))
        .join(name)
}

/// Create the worktree and branch and add the task space to `cfg` (right after its parent
/// and its other tasks). Returns the new space's id. `cfg` still needs saving.
pub fn create(cfg: &mut Config, t: &NewTask) -> Result<String> {
    if t.name.trim().is_empty() {
        bail!("give the task a name");
    }
    let name = slug(t.name);
    let parent = cfg
        .space(t.parent)
        .with_context(|| format!("no space '{}'", t.parent))?
        .clone();
    if parent.task.is_some() {
        bail!(
            "{} is a task itself: make the new task from its repo's space",
            parent.id
        );
    }
    if let Some(a) = t.account.filter(|a| !a.is_empty()) {
        if !cfg.profiles.contains_key(a) {
            bail!("no account (profile) '{a}': see `agentdeck account list`");
        }
    }
    let repo = resolve_repo(&parent, t.repo)?;
    // a repo that is not the space's own: its name goes in the task's id and name, so two repos
    // can both have a task of the same name
    let own = repo_root(&parent);
    let other_repo = !own
        .as_ref()
        .is_some_and(|o| crate::repos::same_path(o, &repo));
    let repo_name = repo
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".into());
    let base = if t.from.trim().is_empty() {
        current_branch(&repo)?
    } else {
        t.from.trim().to_string()
    };
    // a detached checkout has no branch to merge back into (and "HEAD" moves with the task's own)
    if base == "HEAD" {
        bail!("the repo isn't on a branch (detached HEAD): say which branch the task starts from");
    }
    let branch = format!("task/{name}");
    let id = if other_repo {
        slug(&format!("{}-{repo_name}-{name}", parent.id))
    } else {
        slug(&format!("{}-{name}", parent.id))
    };
    if cfg.space(&id).is_some() {
        bail!(
            "there is a task '{name}' in {} already",
            parent.display_name()
        );
    }
    let dir = worktree_dir(&repo, &name);
    if dir.exists() {
        bail!("{} exists already", dir.display());
    }
    if let Some(d) = dir.parent() {
        std::fs::create_dir_all(d).with_context(|| format!("creating {}", d.display()))?;
    }
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            &dir.display().to_string(),
            &base,
        ],
    )?;

    // the agent as the repo's space runs it (same account, flags), new session
    let agent_pane = |kind: AgentKind, id: &str| -> Pane {
        let like = parent
            .panes
            .iter()
            .find(|p| p.agent.as_ref().is_some_and(|a| a.kind == kind));
        let mut p = Pane {
            id: id.into(),
            kind: PaneKind::Agent,
            agent: Some(Agent {
                kind,
                ..Default::default()
            }),
            ..Default::default()
        };
        if let Some(l) = like {
            p.agent = l.agent.clone().map(|a| Agent { resume: None, ..a });
            p.profile = t
                .account
                .filter(|a| !a.is_empty())
                .map(String::from)
                .or_else(|| l.profile.clone());
            p.env = l.env.clone();
            p.env_from = l.env_from.clone();
            p.color = l.color.clone();
        }
        p
    };
    let mut panes = Vec::new();
    match t.starter {
        Starter::Claude => panes.push(agent_pane(AgentKind::Claude, "claude")),
        Starter::Codex => panes.push(agent_pane(AgentKind::Codex, "codex")),
        Starter::Other((name, program, icon)) => {
            let mut one = Space::default();
            one.add_agent_pane(name, program, icon);
            panes.append(&mut one.panes);
        }
        Starter::Shell => {}
    }
    if t.shell || t.starter == Starter::Shell {
        panes.push(Pane {
            id: "shell".into(),
            ..Default::default()
        });
    }
    let space = Space {
        id: id.clone(),
        name: Some(if other_repo {
            format!("{repo_name} · {name}")
        } else {
            name.clone()
        }),
        // a task commits as, and logs in as, the space it branched from (or the account chosen)
        profile: t
            .account
            .filter(|a| !a.is_empty())
            .map(String::from)
            .or_else(|| parent.profile.clone()),
        git_identity: parent.git_identity.clone(),
        color: parent.color.clone(),
        folder: Some(dir.display().to_string()),
        panes,
        task: Some(TaskInfo {
            parent: parent.id.clone(),
            branch,
            base,
            repo: Some(repo.display().to_string()),
        }),
        ..Default::default()
    };
    // after the parent and its tasks
    let at = cfg
        .spaces
        .iter()
        .rposition(|s| s.id == parent.id || s.parent() == Some(parent.id.as_str()))
        .map(|i| i + 1)
        .unwrap_or(cfg.spaces.len());
    cfg.spaces.insert(at, space);
    Ok(id)
}

/// Lines added and removed on a task compared with where it started (commits and work not
/// committed yet).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Changes {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

pub fn changes(task: &Space) -> Option<Changes> {
    let info = task.task.as_ref()?;
    let dir = folder_of(task)?;
    // from where the branch left its base, to the files as they are now
    let from = git(&dir, &["merge-base", &info.base, "HEAD"]).ok()?;
    let out = git(&dir, &["diff", "--shortstat", &from]).ok()?;
    let mut c = parse_shortstat(&out);
    // new files nobody added yet count too
    if let Ok(o) = git(&dir, &["ls-files", "--others", "--exclude-standard"]) {
        let n = o.lines().filter(|l| !l.trim().is_empty()).count() as u32;
        c.files += n;
    }
    Some(c)
}

/// A space's repo now: the branch checked out and the work not committed yet (files
/// changed or new, lines added and removed). None when its folder isn't in a git repo.
pub fn working(s: &Space) -> Option<(String, Changes)> {
    let dir = folder_of(s).filter(|d| d.is_dir())?;
    let branch = current_branch(&dir).ok()?;
    let mut c = git(&dir, &["diff", "--shortstat", "HEAD"])
        .map(|o| parse_shortstat(&o))
        .unwrap_or_default();
    if let Ok(o) = git(&dir, &["ls-files", "--others", "--exclude-standard"]) {
        c.files += o.lines().filter(|l| !l.trim().is_empty()).count() as u32;
    }
    Some((branch, c))
}

/// " 3 files changed, 10 insertions(+), 2 deletions(-)" → Changes.
pub fn parse_shortstat(s: &str) -> Changes {
    let mut c = Changes::default();
    for part in s.split(',') {
        let mut it = part.split_whitespace();
        let Some(n) = it.next().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        match it.next() {
            Some(w) if w.starts_with("file") => c.files = n,
            Some(w) if w.starts_with("insertion") => c.added = n,
            Some(w) if w.starts_with("deletion") => c.removed = n,
            _ => {}
        }
    }
    c
}

/// Remove a worktree folder, waiting for programs that just closed to let go of it.
fn remove_worktree(repo: &Path, dir: &Path, force: bool) -> Result<()> {
    let d = dir.display().to_string();
    let args: Vec<&str> = if force {
        vec!["worktree", "remove", "--force", &d]
    } else {
        vec!["worktree", "remove", &d]
    };
    let mut last = None;
    // a try that could not delete everything still makes git forget the worktree: from then
    // on what is left of the folder is ours to delete
    let mut forgotten = false;
    for i in 0..8 {
        let tried = if forgotten {
            std::fs::remove_dir_all(dir).map_err(anyhow::Error::from)
        } else {
            git(repo, &args).map(drop)
        };
        match tried {
            Ok(()) => return Ok(()),
            Err(e) => {
                let busy = format!("{e:#}");
                if !forgotten && last.is_some() && busy.contains("is not a working tree") {
                    forgotten = true;
                    continue;
                }
                if !(forgotten
                    || busy.contains("Permission denied")
                    || busy.contains("failed to delete")
                    || busy.contains("being used"))
                {
                    return Err(e);
                }
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(300 + 200 * i));
            }
        }
    }
    Err(last
        .map(|e| e.context("a program still has the task's folder open"))
        .unwrap_or_else(|| anyhow::anyhow!("could not remove {d}")))
}

/// Remove a task's space from `cfg` (after its worktree is gone).
fn forget(cfg: &mut Config, id: &str) {
    cfg.spaces.retain(|s| s.id != id);
}

fn task_parts(cfg: &Config, id: &str) -> Result<(Space, TaskInfo, PathBuf, PathBuf)> {
    let task = cfg
        .space(id)
        .with_context(|| format!("no space '{id}'"))?
        .clone();
    let info = task
        .task
        .clone()
        .with_context(|| format!("{id} is not a task"))?;
    let dir = folder_of(&task).context("the task has no folder")?;
    // its own repository, as made; tasks from before that was kept use their space's repo (the
    // space may be gone: the task can still be merged or discarded)
    let repo = info
        .repo
        .as_deref()
        .map(|r| PathBuf::from(crate::util::expand(r)))
        .filter(|r| r.is_dir())
        .or_else(|| cfg.space(&info.parent).and_then(repo_root))
        .context("its repository is gone (and its space's folder is not a git repo)")?;
    Ok((task, info, dir, repo))
}

/// Merge a task back into its base branch (in the repo's own checkout), then remove its
/// worktree, branch and space. Refuses when there's work not committed, when the repo's
/// checkout is on another branch, or when the merge conflicts (nothing is left half-done).
pub fn merge(cfg: &mut Config, id: &str) -> Result<String> {
    let (task, info, dir, repo) = task_parts(cfg, id)?;
    let intact = git(&dir, &["rev-parse", "--git-dir"]).is_ok();
    // a folder git lost track of may hold work nobody committed: merging doesn't delete it
    // (an empty one holds no work: it is what a half-finished removal leaves)
    if !intact && dir.exists() && std::fs::remove_dir(&dir).is_err() {
        bail!("the task's folder lost its link to the repo: discard it instead (it deletes the folder)");
    }
    if intact && !git(&dir, &["status", "--porcelain"])?.is_empty() {
        bail!("the task has changes not committed yet: commit them (or discard the task)");
    }
    // everything on the branch is in its base already (merged before, or nothing done)
    let merged = git(
        &repo,
        &["merge-base", "--is-ancestor", &info.branch, &info.base],
    )
    .is_ok();
    if !merged {
        if !intact {
            bail!("the task's folder lost its link to the repo: discard it instead");
        }
        let on = current_branch(&repo)?;
        if on != info.base {
            bail!(
                "the repo's folder is on {on}, not {}: switch it to {} first",
                info.base,
                info.base
            );
        }
        if !git(&repo, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
            bail!("the repo's folder has changes not committed: commit or stash them first");
        }
        let msg = format!("Merge {}", info.branch);
        let args = ["merge", "--no-ff", "-m", &msg, &info.branch];
        if let Err(e) = git_as(&repo, task.git_identity.as_ref(), &args) {
            let _ = git(&repo, &["merge", "--abort"]);
            bail!("the merge has conflicts, nothing was changed ({e})");
        }
    }
    let gone = if intact {
        remove_worktree(&repo, &dir, false)
    } else {
        Ok(())
    };
    gone.context(format!(
        "merged {} into {}, but its folder is still there",
        info.branch, info.base
    ))?;
    let _ = git(&repo, &["worktree", "prune"]);
    let _ = git(&repo, &["branch", "-d", &info.branch]);
    forget(cfg, id);
    Ok(format!("merged {} into {}", info.branch, info.base))
}

/// Throw a task away: its worktree (with any changes in it), its branch and its space.
pub fn discard(cfg: &mut Config, id: &str) -> Result<String> {
    let (_, info, dir, repo) = task_parts(cfg, id)?;
    if dir.exists() {
        if let Err(e) = remove_worktree(&repo, &dir, true) {
            // half removed already (git lost track of it): delete what's left by hand
            if !format!("{e:#}").contains("is not a working tree") {
                return Err(e);
            }
            // only a folder where tasks go (`<repo>-tasks/…`): never whatever the space points at
            let tasks = worktree_dir(&repo, "x");
            let tasks = tasks.parent().unwrap_or(&repo);
            if !dir.starts_with(tasks) || dir == tasks {
                bail!(
                    "{} isn't in {}: delete it yourself if it should go",
                    dir.display(),
                    tasks.display()
                );
            }
            std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
    }
    let _ = git(&repo, &["worktree", "prune"]);
    let _ = git(&repo, &["branch", "-D", &info.branch]);
    forget(cfg, id);
    Ok(format!("discarded {}", info.branch))
}

/// What discarding would throw away: changed files not committed, and commits not merged.
pub fn discard_loses(cfg: &Config, id: &str) -> Result<(usize, usize)> {
    let (_, info, dir, repo) = task_parts(cfg, id)?;
    let intact = git(&dir, &["rev-parse", "--git-dir"]).is_ok();
    let empty = std::fs::read_dir(&dir).map_or(true, |mut d| d.next().is_none());
    if !intact && !empty {
        bail!("the task's folder lost its link to the repo, so what is in it can't be counted");
    }
    let dirty = git(&dir, &["status", "--porcelain"])
        .map(|o| o.lines().filter(|l| !l.is_empty()).count())
        .unwrap_or(0);
    // of the task's branch, which is what gets deleted (its folder may be on another one)
    let commits = git(
        &repo,
        &[
            "rev-list",
            "--count",
            &format!("{}..{}", info.base, info.branch),
        ],
    )
    .ok()
    .and_then(|n| n.parse().ok())
    .unwrap_or(0);
    Ok((dirty, commits))
}

/// Push the task's branch and open a pull request for it with the GitHub CLI.
pub fn push_and_pr(cfg: &Config, id: &str) -> Result<String> {
    let (task, info, dir, _) = task_parts(cfg, id)?;
    let who = task.git_identity.as_ref();
    let range = format!("{}..{}", info.base, info.branch);
    if git(&dir, &["rev-list", "--count", &range])? == "0" {
        bail!("nothing to send: the task has no commits yet (commit its work first)");
    }
    git_as(&dir, who, &["push", "-u", "origin", &info.branch])?;
    let mut c = Command::new("gh");
    c.current_dir(&dir).args([
        "pr",
        "create",
        "--fill",
        "--base",
        &info.base,
        "--head",
        &info.branch,
    ]);
    if let Some(i) = who {
        c.envs(crate::launch::git_env(i));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    let out = c
        .output()
        .context("running gh (the GitHub CLI) to open the pull request")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        bail!(
            "pushed {}, but the pull request failed: {}",
            info.branch,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortstat() {
        let c = parse_shortstat(" 3 files changed, 10 insertions(+), 2 deletions(-)");
        assert_eq!((c.files, c.added, c.removed), (3, 10, 2));
        let c = parse_shortstat(" 1 file changed, 1 deletion(-)");
        assert_eq!((c.files, c.added, c.removed), (1, 0, 1));
        assert_eq!(parse_shortstat(""), Changes::default());
    }

    /// A repo with one finished (committed) task in it.
    fn repo_with_a_done_task(tag: &str) -> (PathBuf, Config, String) {
        let root = std::env::temp_dir().join(format!("adtask-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).unwrap();
        git(&repo, &["config", "user.email", "t@example.com"]).unwrap();
        git(&repo, &["config", "user.name", "t"]).unwrap();
        let mut cfg = Config::default();
        cfg.spaces.push(Space {
            id: "app".into(),
            folder: Some(repo.display().to_string()),
            ..Default::default()
        });
        let t = NewTask {
            parent: "app",
            name: "done",
            from: "",
            starter: Starter::Shell,
            shell: true,
            account: None,
            repo: None,
        };
        let id = create(&mut cfg, &t).unwrap();
        let dir = folder_of(cfg.space(&id).unwrap()).unwrap();
        std::fs::write(dir.join("b.txt"), "work\n").unwrap();
        git(&dir, &["add", "."]).unwrap();
        git(&dir, &["commit", "-q", "-m", "work"]).unwrap();
        (dir, cfg, id)
    }

    /// Something (a virus scanner, a shell) still sits in the folder when git removes it.
    #[cfg(windows)]
    #[test]
    fn a_folder_busy_for_a_moment_does_not_stop_the_merge() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let (dir, mut cfg, id) = repo_with_a_done_task("busy");
        let mut holder = Command::new("ping")
            .args(["-n", "3", "127.0.0.1"])
            .current_dir(&dir)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let merged = merge(&mut cfg, &id);
        let _ = holder.wait();
        merged.unwrap();
        assert!(!dir.exists() && cfg.space(&id).is_none());
    }

    #[test]
    fn a_task_left_half_removed_can_still_be_merged_away() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let (dir, mut cfg, id) = repo_with_a_done_task("half");
        let repo = dir.parent().unwrap().parent().unwrap().join("app");
        git(&repo, &["merge", "-q", "--no-ff", "-m", "m", "task/done"]).unwrap();
        // git's way of leaving it: unknown to git, the emptied folder still there
        std::fs::remove_dir_all(&dir).unwrap();
        git(&repo, &["worktree", "prune"]).unwrap();
        std::fs::create_dir(&dir).unwrap();
        merge(&mut cfg, &id).unwrap();
        assert!(!dir.exists() && cfg.space(&id).is_none());
    }

    #[test]
    fn a_merge_is_made_as_the_spaces_git_identity() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let (_, mut cfg, id) = repo_with_a_done_task("who");
        let repo = repo_root(cfg.space("app").unwrap()).unwrap();
        cfg.space_mut(&id).unwrap().git_identity = Some(crate::model::GitIdentity {
            name: Some("Space Person".into()),
            email: Some("space@example.com".into()),
            ..Default::default()
        });
        merge(&mut cfg, &id).unwrap();
        assert_eq!(
            git(&repo, &["log", "-1", "--format=%an <%ae>"]).unwrap(),
            "Space Person <space@example.com>"
        );
    }

    #[test]
    fn discarding_says_what_is_lost_even_off_its_branch() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let (dir, cfg, id) = repo_with_a_done_task("lose");
        assert_eq!(discard_loses(&cfg, &id).unwrap(), (0, 1));
        // the agent moved the folder elsewhere: the task's branch still goes with a discard
        git(&dir, &["checkout", "-q", "--detach", "main"]).unwrap();
        assert_eq!(discard_loses(&cfg, &id).unwrap(), (0, 1));
        // git lost track of a folder with files in it: nothing can be counted
        std::fs::remove_file(dir.join(".git")).unwrap();
        std::fs::write(dir.join("c.txt"), "x").unwrap();
        assert!(discard_loses(&cfg, &id).is_err());
    }

    #[test]
    fn accented_names_keep_their_letters() {
        assert_eq!(slug("Añadir botón / v2"), "anadir-boton-v2");
        assert_eq!(slug("ÉXITO"), "exito");
    }

    #[test]
    fn nothing_committed_is_not_pushed() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let (dir, cfg, id) = repo_with_a_done_task("nopr");
        git(&dir, &["reset", "-q", "--hard", "main"]).unwrap();
        let e = push_and_pr(&cfg, &id).unwrap_err().to_string();
        assert!(e.contains("nothing to send"), "{e}");
    }

    #[test]
    fn another_agent_can_have_a_task_of_its_own() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let (_, mut cfg, _) = repo_with_a_done_task("other");
        let t = NewTask {
            parent: "app",
            name: "two",
            from: "",
            starter: Starter::Other(("Gemini", "gemini", "gemini")),
            shell: false,
            account: None,
            repo: None,
        };
        let id = create(&mut cfg, &t).unwrap();
        let panes = &cfg.space(&id).unwrap().panes;
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].command, Some(vec!["gemini".to_string()]));
        assert!(panes[0].agent.is_some());
    }

    #[test]
    fn worktree_beside_repo() {
        let d = worktree_dir(Path::new("C:/code/myapp"), "fix-login");
        assert_eq!(d, Path::new("C:/code/myapp-tasks/fix-login"));
    }

    #[test]
    fn a_repository_can_be_made_where_there_is_none() {
        if Command::new("git").arg("--version").output().is_err() {
            return; // no git here
        }
        let root = std::env::temp_dir().join(format!("adtask-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("newproj");
        let space = Space {
            id: "p".into(),
            folder: Some(dir.display().to_string()),
            ..Default::default()
        };
        assert_eq!(init_folder(&space).as_deref(), Some(dir.as_path()));
        init_repo(&dir).unwrap();
        // a repo with a first commit: a task can be made in it
        assert!(git(&dir, &["rev-parse", "HEAD"]).is_ok());
        assert_eq!(
            repo_root(&space).map(|p| p.file_name().map(|n| n.to_owned())),
            Some(dir.file_name().map(|n| n.to_owned()))
        );
        assert!(init_repo(&dir).is_err(), "already a repo");
        let mut cfg = Config::default();
        cfg.spaces.push(space);
        let id = create(
            &mut cfg,
            &NewTask {
                parent: "p",
                name: "first",
                from: "",
                starter: Starter::Shell,
                shell: true,
                account: None,
                repo: None,
            },
        )
        .unwrap();
        assert!(cfg.space(&id).is_some());
        // the home folder and a drive's top are refused
        if let Some(h) = dirs::home_dir() {
            assert!(init_repo(&h).is_err());
            assert!(init_folder(&Space {
                folder: Some(h.display().to_string()),
                ..Default::default()
            })
            .is_none());
        }
        assert!(init_repo(Path::new(if cfg!(windows) { "C:\\" } else { "/" })).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_space_with_several_repos_makes_the_task_in_the_one_asked_for() {
        if Command::new("git").arg("--version").output().is_err() {
            return; // no git here
        }
        let root = std::env::temp_dir().join(format!("adtask-multi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for name in ["alpha", "beta"] {
            let repo = root.join(name);
            std::fs::create_dir_all(&repo).unwrap();
            let g = |a: &[&str]| git(&repo, a).unwrap();
            g(&["init", "-q", "-b", "main"]);
            g(&["config", "user.email", "t@example.com"]);
            g(&["config", "user.name", "t"]);
            std::fs::write(repo.join("a.txt"), "one\n").unwrap();
            g(&["add", "."]);
            g(&["commit", "-q", "-m", "first"]);
        }
        let mut cfg = Config::default();
        cfg.spaces.push(Space {
            id: "proj".into(),
            folder: Some(root.display().to_string()),
            ..Default::default()
        });
        let new = |repo: Option<&'static str>| NewTask {
            parent: "proj",
            name: "fix it",
            from: "",
            starter: Starter::Shell,
            shell: true,
            account: None,
            repo,
        };
        // the folder is not a repo and holds two: it must be said which
        let e = format!("{:#}", create(&mut cfg, &new(None)).unwrap_err());
        assert!(e.contains("alpha") && e.contains("beta"), "{e}");
        let e = format!("{:#}", create(&mut cfg, &new(Some("gamma"))).unwrap_err());
        assert!(
            e.contains("no repository 'gamma'") && e.contains("alpha"),
            "{e}"
        );
        // a folder outside the space is no repository of it
        let e = format!(
            "{:#}",
            create(&mut cfg, &new(Some("C:\\somewhere\\else"))).unwrap_err()
        );
        assert!(e.contains("no repository"), "{e}");
        // a task in each, with the same name
        let b = create(&mut cfg, &new(Some("beta"))).unwrap();
        let a = create(&mut cfg, &new(Some("ALPHA"))).unwrap();
        assert_eq!(
            (a.as_str(), b.as_str()),
            ("proj-alpha-fix-it", "proj-beta-fix-it")
        );
        let sb = cfg.space(&b).unwrap();
        assert_eq!(sb.name.as_deref(), Some("beta · fix-it"));
        assert!(sb
            .task
            .as_ref()
            .unwrap()
            .repo
            .as_deref()
            .unwrap()
            .ends_with("beta"));
        assert!(root.join("beta-tasks").join("fix-it").is_dir());
        assert!(root.join("alpha-tasks").join("fix-it").is_dir());
        // finishing one uses its own repo, and leaves the other
        discard(&mut cfg, &b).unwrap();
        assert!(!root.join("beta-tasks").join("fix-it").exists());
        assert!(root.join("alpha-tasks").join("fix-it").is_dir());
        assert!(cfg.space(&b).is_none() && cfg.space(&a).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_merge_discard() {
        if Command::new("git").arg("--version").output().is_err() {
            return; // no git here
        }
        let root = std::env::temp_dir().join(format!("adtask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        let g = |a: &[&str]| git(&repo, a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.email", "t@example.com"]);
        g(&["config", "user.name", "t"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-q", "-m", "first"]);

        let mut cfg = Config::default();
        cfg.spaces.push(Space {
            id: "app".into(),
            folder: Some(repo.display().to_string()),
            profile: Some("work".into()),
            git_identity: Some(crate::model::GitIdentity {
                name: Some("Work Me".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        let id = create(
            &mut cfg,
            &NewTask {
                parent: "app",
                name: "Fix it",
                from: "",
                starter: Starter::Shell,
                shell: true,
                account: None,
                repo: None,
            },
        )
        .unwrap();
        assert_eq!(id, "app-fix-it");
        let t = cfg.space(&id).unwrap().clone();
        assert_eq!(t.task.as_ref().unwrap().branch, "task/fix-it");
        assert_eq!(t.task.as_ref().unwrap().base, "main");
        // it commits as, and logs in as, the space it came from
        let parent = cfg.space("app").unwrap();
        assert_eq!(t.profile, parent.profile);
        assert_eq!(t.git_identity, parent.git_identity);
        let dir = folder_of(&t).unwrap();
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        assert_eq!(changes(&t).unwrap().added, 1);
        // not committed: no merge
        assert!(merge(&mut cfg, &id).is_err());
        git(&dir, &["commit", "-q", "-am", "two"]).unwrap();
        merge(&mut cfg, &id).unwrap();
        assert!(cfg.space(&id).is_none());
        // (git may turn line ends into CRLF on Windows)
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt"))
                .unwrap()
                .replace('\r', ""),
            "one\ntwo\n"
        );

        let id = create(
            &mut cfg,
            &NewTask {
                parent: "app",
                name: "throwaway",
                from: "main",
                starter: Starter::Shell,
                shell: true,
                account: None,
                repo: None,
            },
        )
        .unwrap();
        discard(&mut cfg, &id).unwrap();
        assert!(cfg.space(&id).is_none());
        assert!(git(&repo, &["branch", "--list", "task/throwaway"])
            .unwrap()
            .is_empty());

        let new = |cfg: &mut Config, name: &str| {
            create(
                cfg,
                &NewTask {
                    parent: "app",
                    name,
                    from: "",
                    starter: Starter::Shell,
                    shell: true,
                    account: None,
                    repo: None,
                },
            )
        };
        // a folder git lost track of, with work in it: merging refuses and deletes nothing
        let id = new(&mut cfg, "lost").unwrap();
        let dir = folder_of(cfg.space(&id).unwrap()).unwrap();
        std::fs::write(dir.join("wip.txt"), "not committed\n").unwrap();
        std::fs::remove_file(dir.join(".git")).unwrap();
        g(&["worktree", "prune"]);
        assert!(merge(&mut cfg, &id).is_err());
        assert!(dir.join("wip.txt").exists());
        discard(&mut cfg, &id).unwrap();
        assert!(!dir.exists());

        // its space deleted: the task can still be discarded
        let id = new(&mut cfg, "orphan").unwrap();
        let mut gone = cfg.clone();
        gone.spaces.retain(|s| s.id != "app");
        discard(&mut gone, &id).unwrap();

        // a detached checkout: no branch to start from
        let head = g(&["rev-parse", "HEAD"]);
        g(&["checkout", "-q", head.trim()]);
        assert!(new(&mut cfg, "detached").is_err());
        g(&["checkout", "-q", "main"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
