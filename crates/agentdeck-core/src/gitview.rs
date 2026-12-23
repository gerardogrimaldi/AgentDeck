//! What the window's Git view needs from a repository: its state (branch, upstream, files staged
//! and not), a file's diff as lines, and the actions (stage, unstage, discard, commit, switch or
//! make a branch, fetch, pull, push).
//!
//! Everything runs the user's own `git`, with the space's git identity in its environment
//! (`launch::git_env`): commits carry that name and email, and pushes use that SSH key or that
//! GitHub CLI login, so the Git view acts exactly as the space's consoles do.

use crate::model::GitIdentity;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// The old name of a renamed file.
    pub from: Option<String>,
    /// "modified", "new", "deleted", "renamed", "conflict", "untracked"
    pub kind: &'static str,
}

/// A repository now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// The branch, or "(detached)".
    pub branch: String,
    /// The branch it tracks ("origin/main"), if any.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Staged for the next commit.
    pub staged: Vec<Change>,
    /// Changed, not staged (untracked files included).
    pub unstaged: Vec<Change>,
}

/// The environment for git as this space: its identity, and for a GitHub CLI login the
/// credential helper that makes HTTPS pushes go out as that account.
fn command(repo: &Path, id: Option<&GitIdentity>) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(repo);
    // never stop for a question nobody can answer from the window
    c.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(i) = id {
        let env: BTreeMap<String, String> = crate::launch::git_env(i);
        if env.contains_key("GH_CONFIG_DIR") {
            c.args([
                "-c",
                "credential.helper=",
                "-c",
                "credential.helper=!gh auth git-credential",
            ]);
        }
        c.envs(env);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c
}

fn run(repo: &Path, id: Option<&GitIdentity>, args: &[&str]) -> Result<String> {
    let out = command(repo, id)
        .args(args)
        .output()
        .context("running git (is Git installed?)")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let err = if err.is_empty() {
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        } else {
            err
        };
        bail!(
            "{}",
            if err.is_empty() {
                "git failed".into()
            } else {
                err
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The repository's state (`git status --porcelain=v2 --branch`).
pub fn state(repo: &Path) -> Result<State> {
    let out = run(
        repo,
        None,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
            "-z",
        ],
    )?;
    Ok(parse_status(&out))
}

fn kind_of(c: char) -> &'static str {
    match c {
        'M' | 'T' => "modified",
        'A' => "new",
        'D' => "deleted",
        'R' | 'C' => "renamed",
        'U' => "conflict",
        _ => "modified",
    }
}

/// Parse `git status --porcelain=v2 --branch -z`.
pub fn parse_status(out: &str) -> State {
    let mut st = State::default();
    let mut parts = out.split('\0').peekable();
    while let Some(rec) = parts.next() {
        if rec.is_empty() {
            continue;
        }
        if let Some(h) = rec.strip_prefix("# ") {
            if let Some(b) = h.strip_prefix("branch.head ") {
                st.branch = if b == "(detached)" {
                    "(detached)".into()
                } else {
                    b.into()
                };
            } else if let Some(u) = h.strip_prefix("branch.upstream ") {
                st.upstream = Some(u.into());
            } else if let Some(ab) = h.strip_prefix("branch.ab ") {
                for x in ab.split_whitespace() {
                    if let Some(a) = x.strip_prefix('+') {
                        st.ahead = a.parse().unwrap_or(0);
                    } else if let Some(b) = x.strip_prefix('-') {
                        st.behind = b.parse().unwrap_or(0);
                    }
                }
            }
            continue;
        }
        let f: Vec<&str> = rec.splitn(9, ' ').collect();
        match f.first().copied() {
            // ordinary change: "1 XY sub mH mI mW hH hI path"
            Some("1") if f.len() >= 9 => push_xy(&mut st, f[1], f[8], None),
            // rename/copy: "2 XY sub mH mI mW hH hI Xscore path", then the old path
            Some("2") => {
                let f: Vec<&str> = rec.splitn(10, ' ').collect();
                if f.len() >= 10 {
                    let from = parts.next().map(String::from);
                    push_xy(&mut st, f[1], f[9], from);
                }
            }
            // unmerged: "u XY sub m1 m2 m3 mW h1 h2 h3 path"
            Some("u") => {
                let f: Vec<&str> = rec.splitn(11, ' ').collect();
                if f.len() >= 11 {
                    st.unstaged.push(Change {
                        path: f[10].into(),
                        from: None,
                        kind: "conflict",
                    });
                }
            }
            Some("?") => st.unstaged.push(Change {
                path: rec[2..].into(),
                from: None,
                kind: "untracked",
            }),
            _ => {}
        }
    }
    st
}

fn push_xy(st: &mut State, xy: &str, path: &str, from: Option<String>) {
    let mut c = xy.chars();
    let (x, y) = (c.next().unwrap_or('.'), c.next().unwrap_or('.'));
    if x != '.' {
        st.staged.push(Change {
            path: path.into(),
            from: from.clone(),
            kind: kind_of(x),
        });
    }
    if y != '.' {
        st.unstaged.push(Change {
            path: path.into(),
            from,
            kind: kind_of(y),
        });
    }
}

/// One line of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// "@@ -10,7 +10,8 @@ fn main" (where the next lines are)
    Hunk(String),
    Same {
        old: u32,
        new: u32,
        text: String,
    },
    Added {
        new: u32,
        text: String,
    },
    Removed {
        old: u32,
        text: String,
    },
    /// "\ No newline at end of file", binary files…
    Note(String),
}

/// A diff this long is cut (a huge generated file would freeze the view).
const MAX_LINES: usize = 5000;

/// The diff of one file: staged (against the last commit) or not (against what is staged). An
/// untracked file shows whole, as added.
pub fn diff(repo: &Path, c: &Change, staged: bool) -> Result<Vec<Line>> {
    if c.kind == "untracked" {
        let p = repo.join(&c.path);
        let bytes = std::fs::read(&p).with_context(|| format!("reading {}", c.path))?;
        if bytes.contains(&0) {
            return Ok(vec![Line::Note("a binary file".into())]);
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut v: Vec<Line> = text
            .lines()
            .take(MAX_LINES)
            .enumerate()
            .map(|(i, l)| Line::Added {
                new: i as u32 + 1,
                text: l.into(),
            })
            .collect();
        if text.lines().count() > MAX_LINES {
            v.push(Line::Note("… the rest is cut".into()));
        }
        return Ok(v);
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U3"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(&c.path);
    Ok(parse_diff(&run(repo, None, &args)?))
}

/// Parse a unified diff into lines with their numbers.
pub fn parse_diff(out: &str) -> Vec<Line> {
    let mut v = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut started = false;
    for l in out.lines() {
        if v.len() >= MAX_LINES {
            v.push(Line::Note("… the rest is cut".into()));
            break;
        }
        if let Some(h) = l.strip_prefix("@@ ") {
            // "-a,b +c,d @@ context"
            let mut it = h.split_whitespace();
            let o = it.next().unwrap_or("-0");
            let n = it.next().unwrap_or("+0");
            let start = |s: &str| {
                s[1..]
                    .split(',')
                    .next()
                    .and_then(|x| x.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            old = start(o);
            new = start(n);
            started = true;
            v.push(Line::Hunk(format!("@@ {h}")));
            continue;
        }
        if !started {
            if l.starts_with("Binary files") {
                v.push(Line::Note("a binary file".into()));
            }
            continue;
        }
        match l.chars().next() {
            Some('+') => {
                v.push(Line::Added {
                    new,
                    text: l[1..].into(),
                });
                new += 1;
            }
            Some('-') => {
                v.push(Line::Removed {
                    old,
                    text: l[1..].into(),
                });
                old += 1;
            }
            Some('\\') => v.push(Line::Note(l[1..].trim().into())),
            _ => {
                let text = l.strip_prefix(' ').unwrap_or(l).to_string();
                v.push(Line::Same { old, new, text });
                old += 1;
                new += 1;
            }
        }
    }
    v
}

/// Lines added and removed in a diff.
pub fn counts(lines: &[Line]) -> (usize, usize) {
    lines.iter().fold((0, 0), |(a, r), l| match l {
        Line::Added { .. } => (a + 1, r),
        Line::Removed { .. } => (a, r + 1),
        _ => (a, r),
    })
}

pub fn stage(repo: &Path, path: &str) -> Result<()> {
    run(repo, None, &["add", "--", path]).map(|_| ())
}

pub fn stage_all(repo: &Path) -> Result<()> {
    run(repo, None, &["add", "-A"]).map(|_| ())
}

pub fn unstage(repo: &Path, path: &str) -> Result<()> {
    // `restore --staged` needs a first commit; `rm --cached` covers a repo without one
    run(repo, None, &["restore", "--staged", "--", path])
        .or_else(|_| run(repo, None, &["rm", "--cached", "-q", "--", path]))
        .map(|_| ())
}

/// Throw away the changes to a file not staged yet: back to what is staged (or committed). An
/// untracked file is deleted (to the Recycle Bin is not possible from git; the window asks first).
pub fn discard(repo: &Path, c: &Change) -> Result<()> {
    if c.kind == "untracked" {
        let p = repo.join(&c.path);
        if !p.starts_with(repo) {
            bail!("not inside the repository");
        }
        return std::fs::remove_file(&p).with_context(|| format!("deleting {}", c.path));
    }
    run(repo, None, &["restore", "--", &c.path]).map(|_| ())
}

/// Commit what is staged, as the space's identity. Returns git's one-line summary.
pub fn commit(repo: &Path, id: Option<&GitIdentity>, message: &str) -> Result<String> {
    if message.trim().is_empty() {
        bail!("write a message for the commit first");
    }
    let out = run(repo, id, &["commit", "-m", message.trim()])?;
    Ok(out.lines().next().unwrap_or("").to_string())
}

/// The local branches, the current one first.
pub fn branches(repo: &Path) -> Result<Vec<String>> {
    let out = run(
        repo,
        None,
        &[
            "branch",
            "--format=%(HEAD) %(refname:short)",
            "--sort=-committerdate",
        ],
    )?;
    let mut cur = Vec::new();
    let mut rest = Vec::new();
    for l in out.lines() {
        if let Some(b) = l.strip_prefix("* ") {
            cur.push(b.trim().to_string());
        } else {
            rest.push(l.trim().to_string());
        }
    }
    cur.extend(rest);
    Ok(cur)
}

pub fn switch(repo: &Path, branch: &str) -> Result<()> {
    run(repo, None, &["switch", branch]).map(|_| ())
}

pub fn create_branch(repo: &Path, branch: &str) -> Result<()> {
    let b = branch.trim();
    if b.is_empty() || b.contains(char::is_whitespace) || b.starts_with('-') {
        bail!("a branch name has no spaces and doesn't start with -");
    }
    run(repo, None, &["switch", "-c", b]).map(|_| ())
}

/// `fetch`, `pull` (fast-forward only: nothing is merged behind your back) or `push` (setting the
/// upstream the first time), as the space's identity.
pub fn sync(
    repo: &Path,
    id: Option<&GitIdentity>,
    what: &str,
    has_upstream: bool,
) -> Result<String> {
    let out = match what {
        "fetch" => run(repo, id, &["fetch", "--prune"])?,
        "pull" => run(repo, id, &["pull", "--ff-only"])?,
        "push" if has_upstream => run(repo, id, &["push"])?,
        "push" => run(repo, id, &["push", "-u", "origin", "HEAD"])?,
        _ => bail!("unknown action"),
    };
    Ok(out.trim().lines().last().unwrap_or("done").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_status() {
        let out = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
                   1 M. N... 100644 100644 100644 a b src/a.rs\0\
                   1 .M N... 100644 100644 100644 a b src/b.rs\0\
                   1 MM N... 100644 100644 100644 a b both.rs\0\
                   2 R. N... 100644 100644 100644 a b R100 new name.rs\0old name.rs\0\
                   ? notes/todo.md\0";
        let st = parse_status(out);
        assert_eq!(st.branch, "main");
        assert_eq!(st.upstream.as_deref(), Some("origin/main"));
        assert_eq!((st.ahead, st.behind), (2, 1));
        let staged: Vec<_> = st
            .staged
            .iter()
            .map(|c| (c.path.as_str(), c.kind))
            .collect();
        assert_eq!(
            staged,
            vec![
                ("src/a.rs", "modified"),
                ("both.rs", "modified"),
                ("new name.rs", "renamed")
            ]
        );
        assert_eq!(st.staged[2].from.as_deref(), Some("old name.rs"));
        let unstaged: Vec<_> = st
            .unstaged
            .iter()
            .map(|c| (c.path.as_str(), c.kind))
            .collect();
        assert_eq!(
            unstaged,
            vec![
                ("src/b.rs", "modified"),
                ("both.rs", "modified"),
                ("notes/todo.md", "untracked")
            ]
        );
    }

    #[test]
    fn reads_a_diff_with_line_numbers() {
        let out = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -3,3 +3,4 @@ fn f\n same\n-old\n+new\n+more\n end\n\\ No newline at end of file\n";
        let v = parse_diff(out);
        assert_eq!(v[0], Line::Hunk("@@ -3,3 +3,4 @@ fn f".into()));
        assert_eq!(
            v[1],
            Line::Same {
                old: 3,
                new: 3,
                text: "same".into()
            }
        );
        assert_eq!(
            v[2],
            Line::Removed {
                old: 4,
                text: "old".into()
            }
        );
        assert_eq!(
            v[3],
            Line::Added {
                new: 4,
                text: "new".into()
            }
        );
        assert_eq!(
            v[4],
            Line::Added {
                new: 5,
                text: "more".into()
            }
        );
        assert_eq!(
            v[5],
            Line::Same {
                old: 5,
                new: 6,
                text: "end".into()
            }
        );
        assert_eq!(v[6], Line::Note("No newline at end of file".into()));
        assert_eq!(counts(&v), (2, 1));
    }

    #[test]
    fn works_on_a_real_repo() {
        let d = std::env::temp_dir().join(format!("agentdeck-gitview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| run(&d, None, a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a.txt"), "one\ntwo\n").unwrap();
        let id = GitIdentity {
            name: Some("Test Person".into()),
            email: Some("test@example.com".into()),
            ..Default::default()
        };
        stage(&d, "a.txt").unwrap();
        assert_eq!(state(&d).unwrap().staged.len(), 1);
        commit(&d, Some(&id), "first").unwrap();
        assert_eq!(
            g(&["log", "-1", "--format=%an <%ae>"]).trim(),
            "Test Person <test@example.com>"
        );
        std::fs::write(d.join("a.txt"), "one\n2\n").unwrap();
        std::fs::write(d.join("b.txt"), "new file\n").unwrap();
        let st = state(&d).unwrap();
        assert_eq!(st.unstaged.len(), 2);
        let a = st.unstaged.iter().find(|c| c.path == "a.txt").unwrap();
        assert_eq!(counts(&diff(&d, a, false).unwrap()), (1, 1));
        let b = st.unstaged.iter().find(|c| c.path == "b.txt").unwrap();
        assert_eq!(counts(&diff(&d, b, false).unwrap()), (1, 0));
        discard(&d, a).unwrap();
        discard(&d, b).unwrap();
        assert!(state(&d).unwrap().unstaged.is_empty());
        create_branch(&d, "feature").unwrap();
        assert_eq!(branches(&d).unwrap()[0], "feature");
        switch(&d, "main").unwrap();
        assert!(create_branch(&d, "bad name").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
