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

/// Goes before the command when it takes a file: the name is meant as written, not as a
/// pattern (discarding "app/[id]/page" also discarded "app/i/page").
pub(crate) const LITERAL: &str = "--literal-pathspecs";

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
    /// The tracked branch is no longer on the server.
    pub gone: bool,
    pub ahead: u32,
    pub behind: u32,
    /// Staged for the next commit.
    pub staged: Vec<Change>,
    /// Changed, not staged (untracked files included).
    pub unstaged: Vec<Change>,
}

/// The environment for git as this space: its identity, and for a GitHub CLI login what makes
/// HTTPS pushes go out as that account (the same as in its consoles, see `launch::git_env`).
pub(crate) fn command(repo: &Path, id: Option<&GitIdentity>) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(repo);
    // never stop for a question nobody can answer from the window
    c.env("GIT_TERMINAL_PROMPT", "0");
    // looking (status every few seconds) never takes the index lock: otherwise an action at the
    // same moment, here or in a console, fails with "index.lock: File exists"
    c.env("GIT_OPTIONAL_LOCKS", "0");
    if let Some(i) = id {
        let env: BTreeMap<String, String> = crate::launch::git_env(i);
        c.envs(env);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW); // no console window
    }
    c
}

fn run(repo: &Path, id: Option<&GitIdentity>, args: &[&str]) -> Result<String> {
    // another git holding the index lock (a console, an editor) for a moment: wait and try again
    let mut tries = 0;
    let out = loop {
        let out = command(repo, id)
            .args(args)
            .output()
            .context("running git (is Git installed?)")?;
        let locked = !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains(".lock': File exists");
        if !locked || tries >= 4 {
            break out;
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(300 * tries));
    };
    if !out.status.success() {
        let raw = String::from_utf8_lossy(&out.stderr);
        if raw.contains(".lock': File exists") {
            bail!(
                "another git program is working in this repository (a console, an editor). Try again in a moment; if it keeps saying this and nothing else uses the repo, a crashed git left .git\\index.lock behind: delete that file"
            );
        }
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
    let mut counted = false;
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
                counted = true;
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
    // (a repo without a first commit has no counts either)
    st.gone = st.upstream.is_some() && !counted;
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
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

/// The changed parts inside each changed line, in chars of its text (VS Code's diff, run on each
/// block of removed lines and the added lines right after them). Empty for other lines, and for
/// lines that changed whole (their colour already says it).
pub fn word_marks(lines: &[Line]) -> Vec<Vec<std::ops::Range<usize>>> {
    let mut marks = vec![Vec::new(); lines.len()];
    let mut i = 0;
    while i < lines.len() {
        let r0 = i;
        while i < lines.len() && matches!(lines[i], Line::Removed { .. }) {
            i += 1;
        }
        let a0 = i;
        while i < lines.len() && matches!(lines[i], Line::Added { .. }) {
            i += 1;
        }
        let (removed, added) = (a0 - r0, i - a0);
        if removed == 0 && added == 0 {
            i += 1;
            continue;
        }
        // only a block both removes and adds, and not a huge one (it would take long)
        if removed == 0 || added == 0 || removed > 300 || added > 300 {
            continue;
        }
        let text = |k: usize| match &lines[k] {
            Line::Removed { text, .. } | Line::Added { text, .. } => text.clone(),
            _ => String::new(),
        };
        let old: Vec<String> = (r0..a0).map(text).collect();
        let new: Vec<String> = (a0..i).map(text).collect();
        let d = vscode_diff::compute_diff(
            &old,
            &new,
            vscode_diff::DiffOptions {
                algorithm: vscode_diff::DiffAlgorithm::Advanced,
                ignore_trim_whitespace: false,
                max_computation_time_ms: 200,
                compute_moves: false,
                extend_to_subwords: false,
            },
        );
        for ch in &d.changes {
            for m in ch.inner_changes.iter().flatten() {
                mark_range(&mut marks, &old, r0, &m.original);
                mark_range(&mut marks, &new, a0, &m.modified);
            }
        }
    }
    // a line marked from end to end changed whole: no marks
    for (k, m) in marks.iter_mut().enumerate() {
        let len = match &lines[k] {
            Line::Removed { text, .. } | Line::Added { text, .. } => text.chars().count(),
            _ => 0,
        };
        m.sort_by_key(|r| r.start);
        let mut joined: Vec<std::ops::Range<usize>> = Vec::new();
        for r in m.drain(..) {
            match joined.last_mut() {
                Some(l) if r.start <= l.end => l.end = l.end.max(r.end),
                _ => joined.push(r),
            }
        }
        if joined.len() == 1 && joined[0].start == 0 && joined[0].end >= len {
            joined.clear();
        }
        *m = joined;
    }
    marks
}

/// A range of VS Code's diff (1-based lines and columns, end not included) as char ranges on
/// the lines it covers.
fn mark_range(
    marks: &mut [Vec<std::ops::Range<usize>>],
    text: &[String],
    first: usize,
    r: &vscode_diff::Range,
) {
    for line in r.start.line..=r.end.line {
        let Some(t) = line.checked_sub(1).and_then(|l| text.get(l)) else {
            continue;
        };
        let len = t.chars().count();
        let from = if line == r.start.line {
            r.start.column - 1
        } else {
            0
        };
        let to = if line == r.end.line {
            r.end.column - 1
        } else {
            len
        };
        let (from, to) = (from.min(len), to.min(len));
        if from < to {
            marks[first + line - 1].push(from..to);
        }
    }
}

/// One row of a side by side diff: the old line on the left, the new on the right (indexes in
/// the diff's lines), or a hunk or note across both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Across(usize),
    Pair(Option<usize>, Option<usize>),
}

/// The rows of a side by side diff: a block of removed lines faces the added lines after it.
pub fn side_rows(lines: &[Line]) -> Vec<Side> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        match lines[i] {
            Line::Hunk(_) | Line::Note(_) => {
                rows.push(Side::Across(i));
                i += 1;
            }
            Line::Same { .. } => {
                rows.push(Side::Pair(Some(i), Some(i)));
                i += 1;
            }
            Line::Removed { .. } | Line::Added { .. } => {
                let r0 = i;
                while i < lines.len() && matches!(lines[i], Line::Removed { .. }) {
                    i += 1;
                }
                let a0 = i;
                while i < lines.len() && matches!(lines[i], Line::Added { .. }) {
                    i += 1;
                }
                for k in 0..(a0 - r0).max(i - a0) {
                    let l = (r0 + k < a0).then_some(r0 + k);
                    let r = (a0 + k < i).then_some(a0 + k);
                    rows.push(Side::Pair(l, r));
                }
            }
        }
    }
    rows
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
    let mut args = vec![LITERAL, "diff", "--no-color", "--no-ext-diff", "-U3"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(&c.path);
    // a rename is two paths: without the old one the whole file reads as new
    if let (true, Some(f)) = (staged, c.from.as_deref()) {
        args.push(f);
    }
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
    run(repo, None, &[LITERAL, "add", "--", path]).map(|_| ())
}

pub fn stage_all(repo: &Path) -> Result<()> {
    run(repo, None, &["add", "-A"]).map(|_| ())
}

/// Take a staged file out of what is staged. A rename is two paths: both go (else the old
/// path's deletion would stay staged and the next commit would delete it).
pub fn unstage(repo: &Path, c: &Change) -> Result<()> {
    let mut paths = vec![c.path.as_str()];
    if let Some(f) = c.from.as_deref() {
        paths.push(f);
    }
    // `restore --staged` needs a first commit; `rm --cached` covers a repo without one
    let mut args = vec![LITERAL, "restore", "--staged", "--"];
    args.extend(&paths);
    match run(repo, None, &args) {
        Ok(_) => Ok(()),
        // only in a repo without a first commit: elsewhere `rm --cached` would stage a deletion
        Err(_) if run(repo, None, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() => {
            let mut args = vec![LITERAL, "rm", "--cached", "-q", "--"];
            args.push(&c.path);
            run(repo, None, &args).map(|_| ())
        }
        Err(e) => Err(e),
    }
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
    run(repo, None, &[LITERAL, "restore", "--", &c.path]).map(|_| ())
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
        // "(HEAD detached at …)" is where you are, not a branch to switch to or delete
        if l.get(2..).is_some_and(|n| n.starts_with('(')) {
            continue;
        }
        if let Some(b) = l.strip_prefix("* ") {
            cur.push(b.trim().to_string());
        } else {
            rest.push(l.trim().to_string());
        }
    }
    cur.extend(rest);
    Ok(cur)
}

/// A branch name, not an option git would act on ("--abort", "-Xtheirs").
fn branch_name(b: &str) -> Result<&str> {
    let b = b.trim();
    if b.is_empty() || b.starts_with('-') || b.contains(char::is_whitespace) {
        bail!("{b:?} isn't a branch name");
    }
    Ok(b)
}

pub fn switch(repo: &Path, branch: &str) -> Result<()> {
    run(repo, None, &["switch", branch_name(branch)?]).map(|_| ())
}

pub fn create_branch(repo: &Path, branch: &str) -> Result<()> {
    let b = branch.trim();
    if b.is_empty() || b.contains(char::is_whitespace) || b.starts_with('-') {
        bail!("a branch name has no spaces and doesn't start with -");
    }
    run(repo, None, &["switch", "-c", b]).map(|_| ())
}

/// How many commits are only on `branch`: what deleting it would lose.
pub fn only_on(repo: &Path, branch: &str) -> Result<usize> {
    let b = branch_name(branch)?;
    let (full, but) = (format!("refs/heads/{b}"), format!("--exclude={b}"));
    let out = run(
        repo,
        None,
        &[
            "rev-list",
            "--count",
            &full,
            "--not",
            &but,
            "--branches",
            "--remotes",
            "--tags",
        ],
    )?;
    out.trim().parse().context("counting the branch's commits")
}

/// Delete a local branch (the server keeps its copy). With commits that are nowhere else it
/// needs `lose`. Git itself refuses the branch you are on, or one open in a task's folder.
pub fn delete_branch(repo: &Path, branch: &str, lose: bool) -> Result<()> {
    let b = branch_name(branch)?;
    let n = only_on(repo, b)?;
    if n > 0 && !lose {
        bail!("{b} has {n} commit(s) that are nowhere else: deleting it loses them");
    }
    run(repo, None, &["branch", "-D", b]).map(|_| ())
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

// ---------------------------------------------------------------- history

/// One commit in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// "3 hours ago"
    pub when: String,
    /// Branch and tag names pointing at it ("HEAD -> main, origin/main").
    pub refs: String,
    pub subject: String,
}

impl Commit {
    pub fn short(&self) -> &str {
        &self.hash[..self.hash.len().min(8)]
    }
}

/// The last `n` commits of every branch, newest first (`git log --all`).
pub fn log(repo: &Path, n: usize) -> Result<Vec<Commit>> {
    let count = format!("-n{n}");
    let out = run(
        repo,
        None,
        &[
            "log",
            // every branch and tag, but not what is put aside (a stash is commits too)
            "--exclude=refs/stash",
            "--all",
            "--date-order",
            &count,
            "--date=relative",
            "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%ad%x1f%D%x1f%s%x1e",
        ],
    )?;
    Ok(parse_log(&out))
}

pub fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_matches(['\n', '\r']).split('\x1f').collect();
            if f.len() < 7 || f[0].is_empty() {
                return None;
            }
            Some(Commit {
                hash: f[0].into(),
                parents: f[1].split_whitespace().map(String::from).collect(),
                author: f[2].into(),
                email: f[3].into(),
                when: f[4].into(),
                refs: f[5].into(),
                subject: f[6].into(),
            })
        })
        .collect()
}

/// The lanes of a history graph: for each commit, its column and the lines to draw from its row
/// down to the next one ((from column, to column), as the commits' parents continue).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub col: usize,
    pub edges: Vec<(usize, usize)>,
    /// How many columns this row uses (for the width of the graph).
    pub width: usize,
    /// The colour of each edge and of the dot (a number into the view's colours).
    pub colors: Vec<usize>,
    pub dot: usize,
}

/// Colours by column (the compact and per branch layouts: a column is a lane).
fn color_by_column(mut rows: Vec<Row>) -> Vec<Row> {
    for r in &mut rows {
        r.colors = r.edges.iter().map(|&(a, b)| a.max(b)).collect();
        r.dot = r.col;
    }
    rows
}

/// Lay the commits (newest first) out in lanes, like `git log --graph`.
///
/// Each row's edges go from that commit's row down to the next row: the commit's own lines to its
/// parents, and every other lane passing by. A lane that ends at the next commit (it was waiting
/// for it too) bends into that commit's dot.
pub fn graph(commits: &[Commit]) -> Vec<Row> {
    // each lane waits for a commit: the hash it continues to
    let mut lanes: Vec<Option<String>> = Vec::new();
    let mut rows: Vec<Row> = Vec::with_capacity(commits.len());
    for c in commits {
        let here = Some(c.hash.as_str());
        // the commit's column: the lane waiting for it, else a free or new one
        let col = match lanes.iter().position(|l| l.as_deref() == here) {
            Some(i) => i,
            None => match lanes.iter().position(|l| l.is_none()) {
                Some(i) => i,
                None => {
                    lanes.push(None);
                    lanes.len() - 1
                }
            },
        };
        // other lanes waiting for this commit end in it: in the row above, they bend into its dot
        let joining: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(i, l)| *i != col && l.as_deref() == here)
            .map(|(i, _)| i)
            .collect();
        if let Some(prev) = rows.last_mut() {
            for e in prev.edges.iter_mut() {
                if e.0 == e.1 && joining.contains(&e.1) {
                    e.1 = col;
                }
            }
        }
        for &j in &joining {
            lanes[j] = None;
        }
        lanes[col] = None;
        // the lanes that go on past this commit, whatever it does
        let passing: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.is_some())
            .map(|(i, _)| i)
            .collect();
        // its parents: the first goes on in its column, the others in their own lanes; a parent
        // already waited for elsewhere is joined there (the main line keeps left: a lane further
        // right waiting for the first parent comes over to this column)
        let mut edges: Vec<(usize, usize)> = Vec::new();
        let mut moved: Vec<usize> = Vec::new();
        for (k, p) in c.parents.iter().enumerate() {
            if let Some(i) = lanes.iter().position(|l| l.as_deref() == Some(p.as_str())) {
                if k == 0 && col < i {
                    lanes[i] = None;
                    lanes[col] = Some(p.clone());
                    moved.push(i);
                    edges.push((i, col));
                    edges.push((col, col));
                } else {
                    edges.push((col, i));
                }
                continue;
            }
            let i = if k == 0 {
                col
            } else {
                match lanes.iter().position(|l| l.is_none()) {
                    Some(i) => i,
                    None => {
                        lanes.push(None);
                        lanes.len() - 1
                    }
                }
            };
            lanes[i] = Some(p.clone());
            edges.push((col, i));
        }
        for i in passing {
            if !moved.contains(&i) {
                edges.push((i, i));
            }
        }
        edges.sort_unstable();
        edges.dedup();
        while lanes.last().is_some_and(|l| l.is_none()) {
            lanes.pop();
        }
        let width = edges
            .iter()
            .map(|(a, b)| a.max(b) + 1)
            .chain([col + 1])
            .chain(joining.iter().map(|j| j + 1))
            .max()
            .unwrap_or(1);
        rows.push(Row {
            col,
            edges,
            width,
            colors: Vec::new(),
            dot: 0,
        });
    }
    color_by_column(rows)
}

/// How important a branch name is for its lane: main lines first (leftmost), then the
/// development line, releases and hotfixes, then everything else.
fn branch_rank(name: &str) -> u8 {
    let n = name
        .rsplit_once('/')
        .map(|(a, b)| {
            if a == "origin" || a == "upstream" {
                b
            } else {
                name
            }
        })
        .unwrap_or(name);
    match n {
        "main" | "master" | "trunk" => 0,
        "develop" | "development" | "dev" => 1,
        _ if n.starts_with("release") => 2,
        _ if n.starts_with("hotfix") => 3,
        _ => 4,
    }
}

/// The branch names on a commit's refs ("HEAD -> main, origin/main, tag: v1"): local first.
fn branch_names(refs: &str) -> Vec<String> {
    let mut v: Vec<String> = refs
        .split(", ")
        .map(|r| r.trim().trim_start_matches("HEAD -> ").to_string())
        .filter(|r| {
            !r.is_empty() && r != "HEAD" && !r.starts_with("tag: ") && !r.ends_with("/HEAD")
        })
        .collect();
    v.sort_by_key(|r| r.contains('/') as u8);
    v
}

/// Lay the commits out with one lane per branch, kept for the branch's whole life (like
/// git-flow tools): every commit belongs to the branch whose first-parent line reaches it first,
/// main lines take the left lanes, and branches whose times don't overlap share a lane.
pub fn graph_by_branch(commits: &[Commit]) -> Vec<Row> {
    let n = commits.len();
    let index: std::collections::HashMap<&str, usize> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| (c.hash.as_str(), i))
        .collect();
    // the branch tips, most important first, then the newest
    let mut tips: Vec<(u8, usize)> = Vec::new();
    for (i, c) in commits.iter().enumerate() {
        if let Some(name) = branch_names(&c.refs).first() {
            tips.push((branch_rank(name), i));
        }
    }
    tips.sort();
    // which branch (by number) each commit is on: walk each tip's first parents
    let mut owner: Vec<Option<usize>> = vec![None; n];
    let mut chains: Vec<Vec<usize>> = Vec::new();
    let mut ranks: Vec<u8> = Vec::new();
    let mut walk = |start: usize, rank: u8, owner: &mut Vec<Option<usize>>| {
        let b = chains.len();
        let mut chain = Vec::new();
        let mut at = Some(start);
        while let Some(i) = at {
            if owner[i].is_some() {
                break;
            }
            owner[i] = Some(b);
            chain.push(i);
            at = commits[i]
                .parents
                .first()
                .and_then(|p| index.get(p.as_str()).copied());
        }
        if !chain.is_empty() {
            chains.push(chain);
            ranks.push(rank);
        }
    };
    for (rank, i) in tips {
        walk(i, rank, &mut owner);
    }
    // commits no branch reaches (merged branches since deleted): their own lines, newest first
    for i in 0..n {
        if owner[i].is_none() {
            walk(i, 5, &mut owner);
        }
    }
    // each branch's rows: from its newest commit to the commit it starts from (its last
    // commit's first parent, on another branch), so its lane stays free until then
    let span = |b: usize| -> (usize, usize) {
        let ch = &chains[b];
        let top = *ch.iter().min().unwrap_or(&0);
        let last = *ch.iter().max().unwrap_or(&0);
        let bottom = commits[last]
            .parents
            .first()
            .and_then(|p| index.get(p.as_str()).copied())
            .unwrap_or(last);
        (top, bottom.max(last))
    };
    // lanes: the main lines keep the leftmost ones; the rest take the first lane free over
    // their rows (also the rows their merges come in at)
    let mut order: Vec<usize> = (0..chains.len()).collect();
    order.sort_by_key(|&b| (ranks[b], span(b).0));
    let mut lane_of = vec![0usize; chains.len()];
    let mut taken: Vec<Vec<(usize, usize)>> = Vec::new();
    for b in order {
        let (top, bottom) = span(b);
        // merges into this branch's commits from other branches come in above their commit:
        // reserve from the newest merge child too
        let top = chains[b]
            .iter()
            .flat_map(|&i| {
                commits[..i]
                    .iter()
                    .enumerate()
                    .filter(move |(_, c)| c.parents.iter().skip(1).any(|p| *p == commits[i].hash))
                    .map(|(j, _)| j)
            })
            .min()
            .unwrap_or(top)
            .min(top);
        let free = |l: &Vec<(usize, usize)>| l.iter().all(|&(a, z)| bottom < a || top > z);
        let lane = match taken.iter().position(free) {
            Some(l) if ranks[b] > 1 || l == ranks[b] as usize => l,
            _ => {
                taken.push(Vec::new());
                taken.len() - 1
            }
        };
        taken[lane].push((top, bottom));
        lane_of[b] = lane;
    }
    let col = |i: usize| lane_of[owner[i].unwrap_or(0)];
    let width = taken.len().max(1);
    let mut rows: Vec<Row> = (0..n)
        .map(|i| Row {
            col: col(i),
            edges: Vec::new(),
            width,
            colors: Vec::new(),
            dot: 0,
        })
        .collect();
    // the lines: to the first parent down the commit's lane, then over to the parent; to another
    // parent (a merge) over to that branch's lane at once, then down it
    for (i, c) in commits.iter().enumerate() {
        for (k, p) in c.parents.iter().enumerate() {
            let Some(&j) = index.get(p.as_str()) else {
                // the parent is older than what is shown: a line down to the edge
                if i + 1 < n {
                    rows[i].edges.push((col(i), col(i)));
                }
                continue;
            };
            let (a, b) = (col(i), col(j));
            if j == i + 1 {
                rows[i].edges.push((a, b));
            } else if k == 0 {
                for r in rows.iter_mut().take(j - 1).skip(i) {
                    r.edges.push((a, a));
                }
                rows[j - 1].edges.push((a, b));
            } else {
                rows[i].edges.push((a, b));
                for r in rows.iter_mut().take(j).skip(i + 1) {
                    r.edges.push((b, b));
                }
            }
        }
    }
    for r in rows.iter_mut() {
        r.edges.sort_unstable();
        r.edges.dedup();
    }
    color_by_column(rows)
}

/// The colours of the VS Code layout: 0 the checked out branch, 1 its remote, then five more
/// handed out in turn to the other lines.
const VS_HEAD: usize = 0;
const VS_REMOTE: usize = 1;
const VS_TURN: [usize; 5] = [2, 3, 4, 5, 6];

/// Lay the commits out like VS Code's Source Control graph (scmHistory.ts
/// `toISCMHistoryItemViewModelArray`, by way of RSCode's port, Apache-2.0): each row has the lanes
/// coming in and going out; a commit takes over the first lane waiting for it for its first
/// parent and adds lanes for its other parents; lanes move left at once as others end, and each
/// keeps its colour all the way.
pub fn graph_vscode(commits: &[Commit]) -> Vec<Row> {
    // the checked out branch and its remote colour their commits' lines
    let head = commits
        .iter()
        .flat_map(|c| c.refs.split(", "))
        .find_map(|r| r.strip_prefix("HEAD -> "))
        .map(str::to_string);
    let label = |c: &Commit| -> Option<usize> {
        let h = head.as_deref()?;
        let refs: Vec<&str> = c
            .refs
            .split(", ")
            .map(|r| r.trim_start_matches("HEAD -> "))
            .collect();
        if refs.contains(&h) {
            Some(VS_HEAD)
        } else if refs.iter().any(|r| r.strip_prefix("origin/") == Some(h)) {
            Some(VS_REMOTE)
        } else {
            None
        }
    };
    let index: std::collections::HashMap<&str, usize> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| (c.hash.as_str(), i))
        .collect();
    let mut turn = 0;
    let mut next_color = || {
        let c = VS_TURN[turn];
        turn = (turn + 1) % VS_TURN.len();
        c
    };
    // (hash waited for, colour)
    let mut input: Vec<(String, usize)> = Vec::new();
    let mut rows: Vec<Row> = Vec::with_capacity(commits.len());
    // each row's lanes going out: (hash, colour, the column it starts from in this row)
    let mut outs: Vec<Vec<(String, usize, usize)>> = Vec::with_capacity(commits.len());
    for c in commits {
        let circle = input
            .iter()
            .position(|(h, _)| *h == c.hash)
            .unwrap_or(input.len());
        let mut output: Vec<(String, usize, usize)> = Vec::new();
        let mut first_added = false;
        for (k, (h, color)) in input.iter().enumerate() {
            if *h != c.hash {
                // a lane passing by (VS Code drops these at a commit with no parent: kept here)
                output.push((h.clone(), *color, k));
            } else if !first_added {
                if let Some(fp) = c.parents.first() {
                    output.push((fp.clone(), label(c).unwrap_or(*color), circle));
                    first_added = true;
                }
            }
        }
        for (k, p) in c.parents.iter().enumerate().skip(usize::from(first_added)) {
            let color = if k == 0 {
                label(c)
            } else {
                index.get(p.as_str()).and_then(|&j| label(&commits[j]))
            }
            .unwrap_or_else(&mut next_color);
            output.push((p.clone(), color, circle));
        }
        let dot = output
            .get(circle)
            .map(|n| n.1)
            .or(input.get(circle).map(|n| n.1))
            .or_else(|| label(c))
            .unwrap_or(VS_HEAD);
        rows.push(Row {
            col: circle,
            edges: Vec::new(),
            width: input.len().max(output.len()).max(circle + 1),
            colors: Vec::new(),
            dot,
        });
        input = output.iter().map(|(h, c, _)| (h.clone(), *c)).collect();
        outs.push(output);
    }
    // the lines from each row down to the next: every lane going out, from where it starts here
    // to its column at the next row, or into the next commit's dot when it waits for that commit
    for i in 0..rows.len() {
        let next = commits
            .get(i + 1)
            .map(|n| (n.hash.as_str(), rows[i + 1].col));
        let (edges, colors): (Vec<_>, Vec<_>) = outs[i]
            .iter()
            .enumerate()
            .map(|(j, (h, color, from))| {
                let to = match next {
                    Some((nh, nc)) if nh == h => nc,
                    _ => j,
                };
                ((*from, to), *color)
            })
            .unzip();
        rows[i].width = rows[i].width.max(
            edges
                .iter()
                .map(|&(a, b): &(usize, usize)| a.max(b) + 1)
                .max()
                .unwrap_or(0),
        );
        rows[i].edges = edges;
        rows[i].colors = colors;
    }
    rows
}

/// The files a commit changed: (kind, path).
pub fn commit_files(repo: &Path, hash: &str) -> Result<Vec<Change>> {
    let out = run(
        repo,
        None,
        &[
            "-c",
            "core.quotepath=false",
            "show",
            "--diff-merges=first-parent",
            "--no-color",
            "--name-status",
            "--format=",
            "-M",
            hash,
        ],
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let st = f.next()?.chars().next()?;
            let first = f.next()?.to_string();
            let (path, from) = match f.next() {
                Some(new) => (new.to_string(), Some(first)),
                None => (first, None),
            };
            Some(Change {
                path,
                from,
                kind: kind_of(st),
            })
        })
        .collect())
}

/// What a commit changed in one file.
pub fn commit_diff(repo: &Path, hash: &str, path: &str) -> Result<Vec<Line>> {
    let out = run(
        repo,
        None,
        &[
            LITERAL,
            "show",
            "--diff-merges=first-parent",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "--format=",
            hash,
            "--",
            path,
        ],
    )?;
    Ok(parse_diff(&out))
}

// ---------------------------------------------------------------- compare two branches

/// What `head` has that `base` doesn't.
#[derive(Debug, Clone, Default)]
pub struct Comparison {
    /// Commits only on `head`.
    pub ahead: usize,
    /// Commits only on `base`.
    pub behind: usize,
    /// The files `head` changed since the two parted: each with the lines added and removed
    /// (none for a binary file).
    pub files: Vec<(Change, Option<(usize, usize)>)>,
}

/// Two local branches as one range, three dots: from where they parted to the tip of `head`.
/// Full names, so a tag or a file of the same name isn't picked instead.
fn range(base: &str, head: &str) -> Result<String> {
    Ok(format!(
        "refs/heads/{}...refs/heads/{}",
        branch_name(base)?,
        branch_name(head)?
    ))
}

/// What a branch adds to another. Only committed work: nothing is changed or checked out.
pub fn compare(repo: &Path, base: &str, head: &str) -> Result<Comparison> {
    let range = range(base, head)?;
    let counts = run(
        repo,
        None,
        &["rev-list", "--left-right", "--count", &range, "--"],
    )?;
    let mut n = counts.split_whitespace().map(|n| n.parse().unwrap_or(0));
    let (behind, ahead) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
    let diff = |what: &str| run(repo, None, &["diff", what, "-z", "-M", &range, "--"]);
    Ok(Comparison {
        ahead,
        behind,
        files: parse_compared(&diff("--name-status")?, &diff("--numstat")?),
    })
}

/// `git diff --name-status -z` and `--numstat -z` of the same range, joined by path.
fn parse_compared(status: &str, numstat: &str) -> Vec<(Change, Option<(usize, usize)>)> {
    let mut lines = std::collections::HashMap::new();
    let mut f = numstat.split('\0');
    while let Some(entry) = f.next() {
        let mut p = entry.splitn(3, '\t');
        let (Some(a), Some(r), Some(path)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        // a rename leaves the path empty: the old and new names follow
        let path = if path.is_empty() {
            f.next();
            f.next().unwrap_or("")
        } else {
            path
        };
        lines.insert(path, a.parse().ok().zip(r.parse().ok()));
    }
    let mut files = Vec::new();
    let mut f = status.split('\0');
    while let Some(st) = f.next().and_then(|s| s.chars().next()) {
        let Some(first) = f.next() else { break };
        let (path, from) = if matches!(st, 'R' | 'C') {
            let Some(new) = f.next() else { break };
            (new, Some(first.to_string()))
        } else {
            (first, None)
        };
        let change = Change {
            path: path.to_string(),
            from,
            kind: kind_of(st),
        };
        files.push((change, lines.get(path).copied().flatten()));
    }
    files
}

/// What `head` changed in one file of a comparison.
pub fn compare_diff(repo: &Path, base: &str, head: &str, c: &Change) -> Result<Vec<Line>> {
    let range = range(base, head)?;
    let mut args = vec![
        LITERAL,
        "diff",
        "--no-color",
        "--no-ext-diff",
        "-U3",
        "-M",
        &range,
        "--",
        &c.path,
    ];
    // a rename is two paths: without the old one the whole file reads as new
    if let Some(f) = c.from.as_deref() {
        args.push(f);
    }
    let mut lines = parse_diff(&run(repo, None, &args)?);
    // a file only renamed, or with only its permissions changed, has nothing to show
    if lines.is_empty() {
        lines.push(Line::Note(match c.from.as_deref() {
            Some(f) => format!("Only the name changed: it was {f}"),
            None => "No line changed".into(),
        }));
    }
    Ok(lines)
}

// ---------------------------------------------------------------- blame

/// Who last changed each line of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blamed {
    pub hash: String,
    pub author: String,
    /// Seconds since 1970.
    pub time: u64,
    pub summary: String,
    pub line: u32,
    pub text: String,
}

pub fn blame(repo: &Path, path: &str) -> Result<Vec<Blamed>> {
    Ok(parse_blame(&run(
        repo,
        None,
        &["blame", "--line-porcelain", "--", path],
    )?))
}

pub fn parse_blame(out: &str) -> Vec<Blamed> {
    let mut v = Vec::new();
    let (mut hash, mut author, mut time, mut summary, mut line) =
        (String::new(), String::new(), 0u64, String::new(), 0u32);
    for l in out.lines() {
        if let Some(t) = l.strip_prefix('\t') {
            v.push(Blamed {
                hash: hash.clone(),
                author: author.clone(),
                time,
                summary: summary.clone(),
                line,
                text: t.to_string(),
            });
            continue;
        }
        let mut f = l.splitn(2, ' ');
        let key = f.next().unwrap_or("");
        let rest = f.next().unwrap_or("");
        match key {
            "author" => author = rest.into(),
            "author-time" => time = rest.parse().unwrap_or(0),
            "summary" => summary = rest.into(),
            k if k.len() == 40 && k.chars().all(|c| c.is_ascii_hexdigit()) => {
                hash = k.into();
                line = rest
                    .split_whitespace()
                    .nth(1)
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
            }
            _ => {}
        }
    }
    v
}

// ---------------------------------------------------------------- stash

/// A stash entry: ("stash@{0}", its message).
/// A stash entry: its name now ("stash@{1}": it moves as others come and go), its commit (it
/// doesn't) and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    pub entry: String,
    pub hash: String,
    pub subject: String,
}

pub fn stashes(repo: &Path) -> Result<Vec<Stash>> {
    let out = run(repo, None, &["stash", "list", "--format=%gd%x1f%H%x1f%s"])?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\x1f');
            Some(Stash {
                entry: it.next()?.to_string(),
                hash: it.next()?.to_string(),
                subject: it.next().unwrap_or_default().to_string(),
            })
        })
        .collect())
}

/// Put the changes aside (new files too), as the space's identity.
pub fn stash_push(repo: &Path, id: Option<&GitIdentity>, message: &str) -> Result<String> {
    let mut args = vec!["stash", "push", "-u"];
    let m = message.trim();
    if !m.is_empty() {
        args.extend(["-m", m]);
    }
    let out = run(repo, id, &args)?;
    // git's own sentence ("Saved working directory and index state …") says less than this
    Ok(if out.starts_with("Saved ") {
        "put aside".to_string()
    } else {
        out.lines().next().unwrap_or("put aside").to_string()
    })
}

/// "apply", "pop" or "drop" the stash with this commit, wherever it is in the list now (a
/// stash put aside or brought back meanwhile, in a console, moves the others). Gives the name it
/// had.
pub fn stash_do(repo: &Path, what: &str, hash: &str) -> Result<String> {
    if !matches!(what, "apply" | "pop" | "drop") {
        bail!("not a stash action");
    }
    let Some(s) = stashes(repo)?.into_iter().find(|s| s.hash == hash) else {
        bail!("that stash isn't there any more (the list changed): look again");
    };
    run(repo, None, &["stash", what, &s.entry]).map(|_| s.entry)
}

// ---------------------------------------------------------------- merging and conflicts

/// Merge `branch` into the current one, as the space's identity. A conflict isn't an error
/// here: the files in conflict show in the state, to resolve.
pub fn merge(repo: &Path, id: Option<&GitIdentity>, branch: &str) -> Result<String> {
    match run(repo, id, &["merge", "--no-edit", branch_name(branch)?]) {
        Ok(out) => Ok(out.trim().lines().last().unwrap_or("merged").to_string()),
        // name the files: git's own first line is only its progress ("Auto-merging …")
        Err(_) if merging(repo) => {
            let files = run(repo, None, &["diff", "--name-only", "--diff-filter=U"])?;
            let files: Vec<&str> = files.lines().collect();
            Ok(format!("conflicts to resolve: {}", files.join(", ")))
        }
        Err(e) => Err(e),
    }
}

/// A merge is going on (stopped for conflicts).
pub fn merging(repo: &Path) -> bool {
    run(repo, None, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok()
}

pub fn merge_abort(repo: &Path) -> Result<()> {
    run(repo, None, &["merge", "--abort"]).map(|_| ())
}

/// A file in conflict, cut into the parts both sides agree on and the conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Same(Vec<String>),
    /// What this branch has ("ours"), what the other has ("theirs").
    Conflict {
        ours: Vec<String>,
        theirs: Vec<String>,
        theirs_name: String,
    },
}

/// A conflict marker line: exactly seven of `c`, then the end of the line or a space (a
/// Markdown heading's "=========" underline, or a "=======" divider with more, is not one).
fn marker(l: &str, c: char) -> bool {
    let l = l.strip_suffix('\r').unwrap_or(l);
    let n = l.chars().take_while(|&x| x == c).count();
    n == 7 && l[7..].chars().next().is_none_or(|x| x == ' ' || x == '\t')
}

pub fn parse_conflicts(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut same: Vec<String> = Vec::new();
    let mut ours: Vec<String> = Vec::new();
    let mut theirs: Vec<String> = Vec::new();
    // 0: outside, 1: ours, 2: the common base (diff3), 3: theirs
    let mut state = 0;
    for l in text.lines() {
        if state == 0 && marker(l, '<') {
            if !same.is_empty() {
                parts.push(Part::Same(std::mem::take(&mut same)));
            }
            state = 1;
        } else if state == 1 && marker(l, '|') {
            state = 2;
        } else if (state == 1 || state == 2) && marker(l, '=') {
            state = 3;
        } else if state == 3 && marker(l, '>') {
            parts.push(Part::Conflict {
                ours: std::mem::take(&mut ours),
                theirs: std::mem::take(&mut theirs),
                theirs_name: l.trim_start_matches('>').trim().to_string(),
            });
            state = 0;
        } else {
            match state {
                0 => same.push(l.to_string()),
                1 => ours.push(l.to_string()),
                3 => theirs.push(l.to_string()),
                _ => {}
            }
        }
    }
    if !same.is_empty() {
        parts.push(Part::Same(same));
    }
    parts
}

/// How a conflict is resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Ours,
    Theirs,
    Both,
}

/// The file with each conflict resolved as picked (conflicts without a pick stay as they are).
pub fn resolve(parts: &[Part], picks: &[Option<Pick>]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut k = 0;
    for p in parts {
        match p {
            Part::Same(l) => out.extend(l.iter().cloned()),
            Part::Conflict {
                ours,
                theirs,
                theirs_name,
            } => {
                match picks.get(k).copied().flatten() {
                    Some(Pick::Ours) => out.extend(ours.iter().cloned()),
                    Some(Pick::Theirs) => out.extend(theirs.iter().cloned()),
                    Some(Pick::Both) => {
                        out.extend(ours.iter().cloned());
                        out.extend(theirs.iter().cloned());
                    }
                    None => {
                        out.push("<<<<<<< HEAD".into());
                        out.extend(ours.iter().cloned());
                        out.push("=======".into());
                        out.extend(theirs.iter().cloned());
                        out.push(format!(">>>>>>> {theirs_name}"));
                    }
                }
                k += 1;
            }
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// Resolve a file in conflict by deleting it (one side deleted it, and that's the one kept).
pub fn resolve_by_deleting(repo: &Path, path: &str) -> Result<()> {
    run(repo, None, &[LITERAL, "rm", "-q", "--", path]).map(|_| ())
}

/// Write the resolved file and, when no conflict is left in it, mark it resolved (stage it).
pub fn save_resolved(repo: &Path, path: &str, text: &str) -> Result<bool> {
    // a path of the repo: relative, no `..` (starts_with alone doesn't see through `..`)
    let rel = Path::new(path);
    if rel.is_absolute()
        || rel.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        bail!("{path} isn't a path inside the repository");
    }
    let p = repo.join(path);
    // written back the way the file was: its line ends (CRLF or LF) and whether it ended with
    // one (else every line shows as changed)
    let before = std::fs::read(&p).unwrap_or_default();
    let crlf = before.windows(2).any(|w| w == b"\r\n");
    let ends = before.last().is_none_or(|b| *b == b'\n');
    let mut t = text.replace("\r\n", "\n");
    if ends && !t.ends_with('\n') {
        t.push('\n');
    }
    if !ends {
        while t.ends_with('\n') {
            t.pop();
        }
    }
    if crlf {
        t = t.replace('\n', "\r\n");
    }
    let text = t.as_str();
    std::fs::write(&p, text).with_context(|| format!("writing {path}"))?;
    let done = !parse_conflicts(text)
        .iter()
        .any(|x| matches!(x, Part::Conflict { .. }));
    if done {
        stage(repo, path)?;
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_comparison() {
        let status = "M\0src/a b.rs\0R087\0old.rs\0new.rs\0A\0logo.png\0";
        let numstat = "3\t1\tsrc/a b.rs\x002\t0\t\0old.rs\0new.rs\0-\t-\tlogo.png\0";
        let files = parse_compared(status, numstat);
        let seen: Vec<_> = files
            .iter()
            .map(|(c, n)| (c.path.as_str(), c.from.as_deref(), c.kind, *n))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("src/a b.rs", None, "modified", Some((3, 1))),
                ("new.rs", Some("old.rs"), "renamed", Some((2, 0))),
                ("logo.png", None, "new", None),
            ]
        );
        assert!(compare(Path::new("."), "--output=x", "main").is_err());
    }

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

    /// A commit as `id`: a build machine has no git identity of its own.
    fn commit_empty(d: &Path, id: &GitIdentity) {
        run(
            d,
            Some(id),
            &["commit", "--allow-empty", "-q", "-m", "only here"],
        )
        .unwrap();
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
        // feature has nothing of its own: it goes without asking
        assert_eq!(only_on(&d, "feature").unwrap(), 0);
        delete_branch(&d, "feature", false).unwrap();
        create_branch(&d, "work").unwrap();
        commit_empty(&d, &id);
        assert!(
            delete_branch(&d, "work", true).is_err(),
            "the one checked out"
        );
        switch(&d, "main").unwrap();
        assert_eq!(only_on(&d, "work").unwrap(), 1);
        assert!(delete_branch(&d, "work", false).is_err());
        delete_branch(&d, "work", true).unwrap();
        assert_eq!(branches(&d).unwrap(), ["main"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn takes_file_names_as_written_and_knows_what_is_not_a_branch() {
        let d = std::env::temp_dir().join(format!("adgit-lit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| {
            let o = command(&d, None)
                .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
                .args(["-c", "core.autocrlf=false"])
                .args(a)
                .output()
                .unwrap();
            assert!(o.status.success(), "{a:?}");
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("[id]"), "1\n").unwrap();
        std::fs::write(d.join("i"), "1\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-q", "-m", "a"]);
        std::fs::write(d.join("[id]"), "2\n").unwrap();
        std::fs::write(d.join("i"), "2\n").unwrap();
        let picked = Change {
            path: "[id]".into(),
            from: None,
            kind: "modified",
        };
        assert_eq!(counts(&diff(&d, &picked, false).unwrap()), (1, 1));
        stage(&d, "[id]").unwrap();
        assert_eq!(state(&d).unwrap().staged.len(), 1);
        unstage(&d, &picked).unwrap();
        discard(&d, &picked).unwrap();
        let left = state(&d).unwrap().unstaged;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].path, "i");
        g(&["switch", "-q", "--detach"]);
        assert_eq!(branches(&d).unwrap(), ["main"]);
        let gone = parse_status("# branch.head f\0# branch.upstream origin/f\0");
        assert!(gone.gone);
        let fine = parse_status("# branch.upstream origin/f\0# branch.ab +0 -0\0");
        assert!(!fine.gone);
        // a merge commit, with an accented name in it
        g(&["restore", "."]);
        g(&["switch", "-q", "-c", "other"]);
        std::fs::write(d.join("caf\u{e9}.txt"), "x\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-q", "-m", "b"]);
        g(&["switch", "-q", "main"]);
        g(&["merge", "-q", "--no-ff", "other", "-m", "merge"]);
        let head = log(&d, 1).unwrap()[0].hash.clone();
        let files = commit_files(&d, &head).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "caf\u{e9}.txt");
        assert_eq!(
            counts(&commit_diff(&d, &head, &files[0].path).unwrap()),
            (1, 0)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lays_out_a_graph() {
        let c = |h: &str, p: &[&str]| Commit {
            hash: h.into(),
            parents: p.iter().map(|x| x.to_string()).collect(),
            author: String::new(),
            email: String::new(),
            when: String::new(),
            refs: String::new(),
            subject: String::new(),
        };
        // m merges b into a; both come from r
        let commits = vec![
            c("m", &["a", "b"]),
            c("b", &["r"]),
            c("a", &["r"]),
            c("r", &[]),
        ];
        let g = graph(&commits);
        assert_eq!(g[0].col, 0);
        assert_eq!(
            g[0].edges,
            vec![(0, 0), (0, 1)],
            "the merge opens a second lane"
        );
        assert_eq!(g[1].col, 1, "the branch is in its own lane");
        assert!(
            g[1].edges.contains(&(0, 0)),
            "the main lane goes on past the branch's commit"
        );
        assert_eq!(g[2].col, 0);
        assert!(
            g[2].edges.contains(&(1, 0)),
            "the branch's lane comes back to the main line"
        );
        assert_eq!(g[3].col, 0, "the lanes meet at the root");
        assert!(g.iter().all(|r| r.width <= 2));

        // a branch tip above a commit that also continues to the same parent (the case on screen:
        // `other` and `main` both come from `merge`): the lane from `other` must go on to it
        let commits = vec![
            c("other", &["merge"]),
            c("main", &["merge"]),
            c("merge", &["x"]),
            c("x", &[]),
        ];
        let g = graph(&commits);
        assert_eq!(g[0].col, 0);
        assert_eq!(g[1].col, 1);
        assert!(
            g[1].edges.contains(&(0, 0)),
            "other's lane passes main's row"
        );
        assert!(g[1].edges.contains(&(1, 0)), "main joins the same parent");
        assert_eq!(g[2].col, 0);
    }

    #[test]
    fn reads_log_and_blame() {
        let log = "abc123\x1fdef456 777\x1fAna\x1fana@x.com\x1f2 hours ago\x1fHEAD -> main\x1ffix it\x1e\n";
        let v = parse_log(log);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].parents, vec!["def456", "777"]);
        assert_eq!(v[0].subject, "fix it");
        let h = "a".repeat(40);
        let blame = format!("{h} 3 5 1\nauthor Ana\nauthor-time 1700000000\nsummary fix it\nfilename x\n\tlet x = 1;\n");
        let b = parse_blame(&blame);
        assert_eq!(b[0].line, 5);
        assert_eq!(b[0].author, "Ana");
        assert_eq!(b[0].text, "let x = 1;");
    }

    #[test]
    fn resolves_conflicts_per_block() {
        let text = "top\n<<<<<<< HEAD\nmine\n=======\nyours\n>>>>>>> feature\nmiddle\n<<<<<<< HEAD\na\n=======\nb\n>>>>>>> feature\n";
        let parts = parse_conflicts(text);
        assert_eq!(parts.len(), 4);
        let out = resolve(&parts, &[Some(Pick::Theirs), Some(Pick::Both)]);
        assert_eq!(out, "top\nyours\nmiddle\na\nb\n");
        let half = resolve(&parts, &[Some(Pick::Ours), None]);
        assert!(half.contains("<<<<<<< HEAD") && half.starts_with("top\nmine\n"));
    }

    #[test]
    fn history_stash_and_merge_on_a_real_repo() {
        let d = std::env::temp_dir().join(format!("agentdeck-gitview2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let id = GitIdentity {
            name: Some("Test Person".into()),
            email: Some("test@example.com".into()),
            ..Default::default()
        };
        let g = |a: &[&str]| run(&d, Some(&id), a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("f.txt"), "one\n").unwrap();
        stage_all(&d).unwrap();
        commit(&d, Some(&id), "first").unwrap();
        create_branch(&d, "feature").unwrap();
        std::fs::write(d.join("f.txt"), "two\n").unwrap();
        stage_all(&d).unwrap();
        commit(&d, Some(&id), "on feature").unwrap();
        switch(&d, "main").unwrap();
        std::fs::write(d.join("f.txt"), "three\n").unwrap();
        stage_all(&d).unwrap();
        commit(&d, Some(&id), "on main").unwrap();
        let commits = log(&d, 50).unwrap();
        assert_eq!(commits.len(), 3);
        let files = commit_files(&d, &commits[0].hash).unwrap();
        assert_eq!(files[0].path, "f.txt");
        assert!(!commit_diff(&d, &commits[0].hash, "f.txt")
            .unwrap()
            .is_empty());
        assert_eq!(blame(&d, "f.txt").unwrap()[0].author, "Test Person");
        // stash
        std::fs::write(d.join("f.txt"), "dirty\n").unwrap();
        stash_push(&d, Some(&id), "wip").unwrap();
        assert_eq!(stashes(&d).unwrap().len(), 1);
        assert!(state(&d).unwrap().unstaged.is_empty());
        let s = stashes(&d).unwrap().remove(0);
        stash_do(&d, "pop", &s.hash).unwrap();
        // gone now: an action on it says so instead of acting on another one
        assert!(stash_do(&d, "drop", &s.hash).is_err());
        assert!(!state(&d).unwrap().unstaged.is_empty());
        discard(&d, &state(&d).unwrap().unstaged[0]).unwrap();
        // a merge with a conflict, resolved in place
        let msg = merge(&d, Some(&id), "feature").unwrap();
        assert!(msg.starts_with("conflicts"), "{msg}");
        assert!(!msg.contains("Auto-merging"), "{msg}");
        assert!(merging(&d));
        let st = state(&d).unwrap();
        assert_eq!(st.unstaged[0].kind, "conflict");
        let text = std::fs::read_to_string(d.join("f.txt")).unwrap();
        let parts = parse_conflicts(&text);
        let done = save_resolved(&d, "f.txt", &resolve(&parts, &[Some(Pick::Theirs)])).unwrap();
        assert!(done);
        commit(&d, Some(&id), "merged").unwrap();
        assert!(!merging(&d));
        assert_eq!(
            std::fs::read_to_string(d.join("f.txt")).unwrap().trim(),
            "two"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_lane_per_branch() {
        let c = |h: &str, p: &[&str], refs: &str| Commit {
            hash: h.into(),
            parents: p.iter().map(|x| x.to_string()).collect(),
            author: String::new(),
            email: String::new(),
            when: String::new(),
            refs: refs.into(),
            subject: String::new(),
        };
        // feature (newest) comes from develop, which comes from main; main got a merge of develop
        let commits = vec![
            c("f2", &["f1"], "feature/x"),
            c("m2", &["m1", "d2"], "HEAD -> main"),
            c("d2", &["d1"], "develop"),
            c("f1", &["d1"], ""),
            c("d1", &["m1"], ""),
            c("m1", &[], ""),
        ];
        let g = graph_by_branch(&commits);
        let col = |h: &str| g[commits.iter().position(|x| x.hash == h).unwrap()].col;
        assert_eq!(col("m2"), 0, "main keeps the leftmost lane");
        assert_eq!(col("m1"), 0);
        assert_eq!(col("d2"), 1, "develop the next one");
        assert_eq!(col("d1"), 1);
        assert_eq!(col("f2"), col("f1"), "a branch keeps its lane");
        assert!(col("f2") >= 2);
        // the merge into main reaches develop's lane at once
        assert!(g[1].edges.contains(&(0, 1)));
    }

    #[test]
    fn waits_for_another_gits_lock() {
        let d = std::env::temp_dir().join(format!("agentdeck-gitlock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run(&d, None, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(d.join("a.txt"), "x\n").unwrap();
        // another git holds the lock for a moment
        let lock = d.join(".git").join("index.lock");
        std::fs::write(&lock, "").unwrap();
        let l2 = lock.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = std::fs::remove_file(l2);
        });
        stage(&d, "a.txt").expect("it waits and goes on");
        t.join().unwrap();
        assert_eq!(state(&d).unwrap().staged.len(), 1);
        // a lock left behind for good: said plainly
        std::fs::write(&lock, "").unwrap();
        std::fs::write(d.join("b.txt"), "y\n").unwrap();
        let e = stage(&d, "b.txt").unwrap_err().to_string();
        assert!(e.contains("another git program"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn marks_changed_words_and_pairs_sides() {
        let l = |s: &str| s.to_string();
        let lines = vec![
            Line::Hunk(l("@@ -1,3 +1,3 @@")),
            Line::Same {
                old: 1,
                new: 1,
                text: l("fn main() {"),
            },
            Line::Removed {
                old: 2,
                text: l("    println!(\"hello from feature\");"),
            },
            Line::Added {
                new: 2,
                text: l("    println!(\"hello from main\");"),
            },
            Line::Added {
                new: 3,
                text: l("    run();"),
            },
            Line::Same {
                old: 3,
                new: 4,
                text: l("}"),
            },
        ];
        let m = word_marks(&lines);
        let word = |k: usize| match &lines[k] {
            Line::Removed { text, .. } | Line::Added { text, .. } => m[k]
                .iter()
                .map(|r| text.chars().skip(r.start).take(r.len()).collect::<String>())
                .collect::<Vec<_>>(),
            _ => vec![],
        };
        assert_eq!(word(2), vec!["feature"]);
        assert_eq!(word(3).concat(), "main");
        // a line that is new whole: no marks
        assert!(m[4].is_empty());
        assert!(m[0].is_empty() && m[1].is_empty() && m[5].is_empty());
        assert_eq!(
            side_rows(&lines),
            vec![
                Side::Across(0),
                Side::Pair(Some(1), Some(1)),
                Side::Pair(Some(2), Some(3)),
                Side::Pair(None, Some(4)),
                Side::Pair(Some(5), Some(5)),
            ]
        );
    }

    #[test]
    fn lays_out_like_vscode() {
        let c = |h: &str, p: &[&str], refs: &str| Commit {
            hash: h.into(),
            parents: p.iter().map(|x| x.to_string()).collect(),
            author: String::new(),
            email: String::new(),
            when: String::new(),
            refs: refs.into(),
            subject: String::new(),
        };
        // m merges b into a; both come from r; x is a second root with its own line (z on it)
        let commits = vec![
            c("m", &["a", "b"], "HEAD -> main"),
            c("z", &["x"], "other"),
            c("b", &["r"], ""),
            c("a", &["r"], ""),
            c("x", &[], ""),
            c("r", &[], ""),
        ];
        let g = graph_vscode(&commits);
        // m: first parent a in lane 0 (main's colour), b in lane 1
        assert_eq!(g[0].col, 0);
        assert_eq!(g[0].edges, vec![(0, 0), (0, 1)]);
        assert_eq!(g[0].colors[0], VS_HEAD);
        // z starts a third lane
        assert_eq!(g[1].col, 2);
        assert_eq!(g[1].edges, vec![(0, 0), (1, 1), (2, 2)]);
        // b (lane 1) goes on to r; a (lane 0) too: both wait for r
        assert_eq!(g[2].col, 1);
        assert_eq!(g[3].col, 0);
        // x has no parent: the lanes passing it go on (VS Code would drop them)
        // (both lanes still wait for r, so x is in the third; they meet in r's dot)
        assert_eq!(g[4].col, 2);
        assert_eq!(g[4].edges, vec![(0, 0), (1, 0)]);
        assert_eq!(g[5].col, 0);
        // each lane keeps its colour as it goes down
        let main_color = g[0].colors[0];
        assert!(g
            .iter()
            .take(4)
            .all(|r| r.colors.first() == Some(&main_color)));
    }

    #[test]
    fn unstages_a_rename_whole() {
        let d = std::env::temp_dir().join(format!("agentdeck-unrename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| run(&d, None, a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "T"]);
        g(&["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("a.rs"), "fn a() {}\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "a"]);
        g(&["mv", "a.rs", "b.rs"]);
        let st = state(&d).unwrap();
        let c = st
            .staged
            .iter()
            .find(|c| c.path == "b.rs")
            .expect("the rename")
            .clone();
        assert_eq!(c.from.as_deref(), Some("a.rs"));
        unstage(&d, &c).unwrap();
        // nothing staged any more: a.rs isn't left deleted in the index
        assert!(
            state(&d).unwrap().staged.is_empty(),
            "{:?}",
            state(&d).unwrap().staged
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn conflict_markers_are_exact_and_line_ends_kept() {
        // a Markdown heading's underline inside ours is not the separator
        let t = "<<<<<<< HEAD\nTitle\n=========\nmine\n=======\ntheirs\n>>>>>>> other\n";
        let parts = parse_conflicts(t);
        let Part::Conflict { ours, theirs, .. } = &parts[0] else {
            panic!("{parts:?}")
        };
        assert_eq!(ours, &["Title", "=========", "mine"]);
        assert_eq!(theirs, &["theirs"]);
        // a CRLF file stays CRLF, and without a final newline when it had none
        let d = std::env::temp_dir().join(format!("agentdeck-crlf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        run(&d, None, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(
            d.join("a.txt"),
            "x\r\n<<<<<<< HEAD\r\nm\r\n=======\r\nt\r\n>>>>>>> o\r\ny",
        )
        .unwrap();
        let parts = parse_conflicts(&std::fs::read_to_string(d.join("a.txt")).unwrap());
        let text = resolve(&parts, &[Some(Pick::Ours)]);
        assert!(save_resolved(&d, "a.txt", &text).unwrap());
        assert_eq!(
            std::fs::read_to_string(d.join("a.txt")).unwrap(),
            "x\r\nm\r\ny"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_options_as_branches_and_paths_outside() {
        let d = std::env::temp_dir().join(format!("agentdeck-guards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("repo")).unwrap();
        let r = d.join("repo");
        run(&r, None, &["init", "-q", "-b", "main"]).unwrap();
        assert!(merge(&r, None, "--abort").is_err());
        assert!(merge(&r, None, "-Xtheirs").is_err());
        assert!(switch(&r, "--orphan").is_err());
        // a file beside the repo: not reachable with ..
        std::fs::write(d.join("outside.txt"), "keep\n").unwrap();
        assert!(save_resolved(&r, "../outside.txt", "").is_err());
        assert_eq!(
            std::fs::read_to_string(d.join("outside.txt")).unwrap(),
            "keep\n"
        );
        // not in conflict: of_conflict says so instead of an empty merge
        std::fs::write(r.join("a.txt"), "x\n").unwrap();
        let e = crate::merge3::Merge::of_conflict(&r, "a.txt")
            .unwrap_err()
            .to_string();
        assert!(e.contains("isn't in conflict"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
