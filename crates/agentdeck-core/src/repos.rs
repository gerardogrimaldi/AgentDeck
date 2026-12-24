//! The git repositories a space works in, found by looking at its folder and at the folder of each
//! pane: a repo that contains the folder, or (for a folder that is not in a repo, like a projects
//! folder) every repo one level under it. Then each repo's branch and the files not committed yet.

use crate::model::{Pane, Space};
use crate::task::git;
use crate::util::expand;
use std::path::{Path, PathBuf};

/// A repository found for a space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// The folder's name.
    pub name: String,
    pub path: PathBuf,
}

/// One file not committed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// "modified", "new", "deleted", "renamed"…
    pub status: String,
    pub path: String,
}

/// A repo now: its branch and the work not committed yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoStatus {
    pub branch: String,
    pub files: Vec<FileChange>,
    pub added: u32,
    pub removed: u32,
}

/// At most this many repos for one space (a folder full of them is not a project).
const MAX_REPOS: usize = 60;

fn is_repo(p: &Path) -> bool {
    p.join(".git").exists()
}

/// Are these the same folder, whatever the spelling (case, slashes, `~`, a link)?
pub fn same_path(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    match (canon(a), canon(b)) {
        (Some(x), Some(y)) => x == y,
        _ => {
            let norm = |p: &Path| {
                p.to_string_lossy()
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_lowercase()
            };
            norm(a) == norm(b)
        }
    }
}

/// A folder too wide to be one project's repository: the home folder and a drive's top. A
/// repository there (a dotfiles repo is common) takes in everything under it.
fn too_wide(d: &Path) -> bool {
    d.parent().is_none() || dirs::home_dir().is_some_and(|h| same_path(&h, d))
}

/// `p` if it is a repo's top, or the nearest folder above it that is (not the home folder or a
/// drive's top: those would swallow every project folder inside them).
fn repo_containing(p: &Path) -> Option<PathBuf> {
    let mut cur = Some(p);
    for _ in 0..10 {
        let d = cur?;
        if is_repo(d) && !too_wide(d) {
            return Some(d.to_path_buf());
        }
        cur = d.parent();
    }
    None
}

/// The repos directly inside `p`. Remembered per folder: listed again only when the folder
/// changed (a subfolder added or removed changes its date) or a minute went by (a `.git` made
/// inside a subfolder doesn't change it). Spaces are looked at every few seconds, and a folder
/// with a thousand subfolders took seconds to go through each time.
fn children_repos(p: &Path) -> Vec<PathBuf> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    use std::time::{Duration, Instant, SystemTime};
    type Seen = HashMap<PathBuf, (Option<SystemTime>, Instant, Vec<PathBuf>)>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Default::default);
    let changed = std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let Some((when, at, v)) = SEEN.lock().ok().and_then(|m| m.get(p).cloned()) {
        if when == changed && at.elapsed() < Duration::from_secs(60) {
            return v;
        }
    }
    let Ok(rd) = std::fs::read_dir(p) else {
        return Vec::new();
    };
    // the listing says which entries are folders: no extra look at each one (but a link, a
    // symlink or junction, says only that it's a link: those are looked at)
    let v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_type()
                .is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()))
        })
        .map(|e| e.path())
        .filter(|c| is_repo(c))
        .take(MAX_REPOS)
        .collect();
    if let Ok(mut m) = SEEN.lock() {
        if m.len() > 200 {
            m.clear();
        }
        m.insert(p.to_path_buf(), (changed, Instant::now(), v.clone()));
    }
    v
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

/// The folder a pane works in: its own `cwd` (relative ones from the space's folder), else the
/// space's folder.
pub fn pane_dir(space: &Space, pane: &Pane) -> Option<PathBuf> {
    let base = space
        .folder
        .as_deref()
        .filter(|f| !f.is_empty())
        .map(|f| PathBuf::from(expand(f)));
    match pane.cwd.as_deref().filter(|c| !c.is_empty()) {
        Some(c) => {
            let p = PathBuf::from(expand(c));
            if p.is_absolute() {
                Some(p)
            } else {
                base.map(|b| b.join(p))
            }
        }
        None => base,
    }
}

/// The repos of a space, by name. Remote panes (ssh, WSL, Docker) have no local folder and add none.
pub fn find(space: &Space) -> Vec<Repo> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(f) = space.folder.as_deref().filter(|f| !f.is_empty()) {
        dirs.push(PathBuf::from(expand(f)));
    }
    for p in &space.panes {
        if p.remote.is_none() {
            if let Some(d) = pane_dir(space, p) {
                dirs.push(d);
            }
        }
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for d in dirs {
        if !d.is_dir() {
            continue;
        }
        let here = match repo_containing(&d) {
            Some(r) => vec![r],
            None => children_repos(&d),
        };
        for r in here {
            if !found.contains(&r) {
                found.push(r);
            }
        }
        if found.len() >= MAX_REPOS {
            break;
        }
    }
    let mut v: Vec<Repo> = found
        .into_iter()
        .map(|path| Repo {
            name: name_of(&path),
            path,
        })
        .collect();
    v.sort_by_key(|r| r.name.to_lowercase());
    v
}

/// The repo (an index into `repos`) a pane works in: the one that holds its folder.
pub fn repo_of_pane(repos: &[Repo], space: &Space, pane: &Pane) -> Option<usize> {
    if pane.remote.is_some() {
        return None;
    }
    let dir = pane_dir(space, pane)?;
    repos
        .iter()
        .enumerate()
        .filter(|(_, r)| dir.starts_with(&r.path))
        .max_by_key(|(_, r)| r.path.components().count())
        .map(|(i, _)| i)
}

fn status_word(xy: &str) -> &'static str {
    if xy == "??" {
        return "new";
    }
    match xy.chars().find(|c| *c != ' ') {
        Some('M') => "modified",
        Some('A') => "added",
        Some('D') => "deleted",
        Some('R') => "renamed",
        Some('C') => "copied",
        Some('U') => "conflict",
        _ => "changed",
    }
}

/// A repo's branch and the files not committed yet. None when git cannot read it.
pub fn status(path: &Path) -> Option<RepoStatus> {
    let branch = git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap_or_else(|_| "(no commits yet)".into());
    let out = git(path, &["status", "--porcelain=v1"]).ok()?;
    // "XY path" (X or Y may be a space; the helper trims the first line's leading one)
    let files: Vec<FileChange> = out
        .lines()
        .filter_map(|l| {
            let (xy, p) = l.trim_start().split_once(' ')?;
            Some(FileChange {
                status: status_word(xy).to_string(),
                path: p.trim().trim_matches('"').to_string(),
            })
        })
        .collect();
    let stat = git(path, &["diff", "--shortstat", "HEAD"])
        .map(|o| crate::task::parse_shortstat(&o))
        .unwrap_or_default();
    Some(RepoStatus {
        branch,
        files,
        added: stat.added,
        removed: stat.removed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agentdeck-repos-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake_repo(p: &Path) {
        fs::create_dir_all(p.join(".git")).unwrap();
    }

    #[test]
    fn a_projects_folder_gives_its_repos_and_a_pane_in_a_repo_gives_that_repo() {
        let root = tmp("find");
        fake_repo(&root.join("alpha"));
        fake_repo(&root.join("Beta"));
        fs::create_dir_all(root.join("not-a-repo")).unwrap();
        // a pane working inside a repo that is elsewhere, in a subfolder of it
        let other = tmp("other");
        fake_repo(&other.join("gamma"));
        fs::create_dir_all(other.join("gamma").join("src")).unwrap();
        let space = Space {
            id: "s".into(),
            folder: Some(root.display().to_string()),
            panes: vec![
                Pane {
                    id: "a".into(),
                    cwd: Some(other.join("gamma").join("src").display().to_string()),
                    ..Default::default()
                },
                Pane {
                    id: "b".into(),
                    cwd: Some("alpha".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let repos = find(&space);
        let names: Vec<&str> = repos.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Beta", "gamma"]);
        // each pane maps to the repo that holds its folder
        assert_eq!(
            repo_of_pane(&repos, &space, &space.panes[0]).map(|i| repos[i].name.as_str()),
            Some("gamma")
        );
        assert_eq!(
            repo_of_pane(&repos, &space, &space.panes[1]).map(|i| repos[i].name.as_str()),
            Some("alpha")
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn the_same_folder_is_the_same_whatever_its_spelling() {
        let root = tmp("same");
        let p = root.join("MyApp");
        fs::create_dir_all(&p).unwrap();
        assert!(same_path(&p, &p));
        // another case and slashes (Windows paths are not case sensitive; elsewhere only the slashes)
        let spelled = PathBuf::from(p.display().to_string().replace('\\', "/"));
        assert!(same_path(&p, &spelled));
        if cfg!(windows) {
            let upper = PathBuf::from(p.display().to_string().to_uppercase());
            assert!(same_path(&p, &upper));
        }
        assert!(!same_path(&p, &root));
        // a repo in the home folder or a drive's top never takes in a projects folder
        assert!(too_wide(Path::new(if cfg!(windows) {
            "C:\\"
        } else {
            "/"
        })));
        if let Some(h) = dirs::home_dir() {
            assert!(too_wide(&h));
        }
        assert!(!too_wide(&p));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn status_reads_the_branch_and_the_files() {
        let root = tmp("status");
        let run = |args: &[&str]| {
            git(&root, args).unwrap();
        };
        run(&["init", "-q"]);
        run(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "i",
        ]);
        fs::write(root.join("a.txt"), "one\n").unwrap();
        run(&["add", "a.txt"]);
        run(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "a",
        ]);
        fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(root.join("b.txt"), "new\n").unwrap();
        let st = status(&root).unwrap();
        assert!(!st.branch.is_empty());
        let mut got: Vec<(String, String)> = st
            .files
            .iter()
            .map(|f| (f.status.clone(), f.path.clone()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("modified".to_string(), "a.txt".to_string()),
                ("new".to_string(), "b.txt".to_string())
            ]
        );
        assert_eq!(st.added, 1);
        let _ = fs::remove_dir_all(&root);
    }
}
