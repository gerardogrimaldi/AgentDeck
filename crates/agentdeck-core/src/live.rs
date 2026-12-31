//! What is running right now. Every pane started by AgentDeck runs under an
//! `agentdeck exec-pane <space>/<pane>` supervisor, so finding those processes tells us
//! which panes are live; the supervisor's children are the real programs. Only the supervisors
//! of this copy's config folder count: a second copy (a test, another AGENTDECK_HOME) has panes
//! of its own, and "stop all" in one must not end the other's.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Supervisor alive and its program is running.
    Running,
    /// Supervisor alive without a program: waiting (delay, dependencies, restart backoff)
    /// or showing an error and waiting for Enter.
    Waiting,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaneLive {
    pub target: String,
    pub state: State,
    pub supervisor_pid: u32,
    /// The program(s) the supervisor started (direct children).
    pub child_pids: Vec<u32>,
}

pub struct Live {
    sys: System,
    /// This copy's config folder, as `home_key` writes it.
    home: String,
}

/// A folder's path in one spelling, to compare two of them.
fn home_key(dir: &Path) -> String {
    let t = dir.to_string_lossy();
    let t = t.trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        t.replace('/', "\\").to_lowercase()
    } else {
        t.to_string()
    }
}

/// The config folder of a process with these variables: its AGENTDECK_HOME, else `usual`.
fn home_in(environ: &[OsString], usual: &str) -> String {
    environ
        .iter()
        .filter_map(|v| v.to_str()?.split_once('='))
        .find(|(k, v)| k.eq_ignore_ascii_case("AGENTDECK_HOME") && !v.trim().is_empty())
        .map(|(_, v)| home_key(Path::new(&crate::util::expand(v))))
        .unwrap_or_else(|| usual.to_string())
}

fn usual_home() -> String {
    crate::store::default_dir()
        .map(|d| home_key(&d))
        .unwrap_or_default()
}

impl Live {
    pub fn new() -> anyhow::Result<Live> {
        let sys = System::new().map_err(|e| anyhow::anyhow!("reading the process list: {e:?}"))?;
        let home = crate::store::Home::locate()
            .map(|h| home_key(&h.dir))
            .unwrap_or_default();
        Ok(Live { sys, home })
    }

    /// Threads are left out: on Linux each carries its process's command line, so one could be
    /// taken for a pane's supervisor, and the shell under it missed by Stop.
    fn refresh(&mut self) {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cmd(UpdateKind::OnlyIfNotSet),
        );
    }

    /// target ("space/pane") → live info, for every pane started by AgentDeck.
    pub fn scan(&mut self) -> BTreeMap<String, PaneLive> {
        self.refresh();
        let children = real_children(self.sys.processes().iter().filter_map(|(pid, p)| {
            let name = p.name().to_string_lossy().to_ascii_lowercase();
            (name != "conhost.exe" && name != "openconsole.exe")
                .then(|| (*pid, p.parent(), p.start_time()))
        }));
        let supervisors: Vec<(Pid, String)> = self
            .sys
            .processes()
            .iter()
            .filter_map(|(pid, p)| Some((*pid, exec_pane_target(p.cmd())?)))
            .collect();
        // their variables, to tell whose they are (read for these processes only)
        let pids: Vec<Pid> = supervisors.iter().map(|s| s.0).collect();
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            false,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_environ(UpdateKind::OnlyIfNotSet),
        );
        let usual = usual_home();
        let mut out = BTreeMap::new();
        for (pid, target) in supervisors {
            let Some(p) = self.sys.process(pid) else {
                continue;
            };
            if home_in(p.environ(), &usual) != self.home {
                continue;
            }
            let kids: Vec<u32> = children
                .get(&pid)
                .map(|v| v.iter().map(|p| p.as_u32()).collect())
                .unwrap_or_default();
            out.insert(
                target.clone(),
                PaneLive {
                    target,
                    state: if kids.is_empty() {
                        State::Waiting
                    } else {
                        State::Running
                    },
                    supervisor_pid: pid.as_u32(),
                    child_pids: kids,
                },
            );
        }
        out
    }

    pub fn running_targets(&mut self) -> HashSet<String> {
        self.scan().into_keys().collect()
    }

    /// Stop a pane: the supervisor first (so it can't restart anything), then every
    /// process it started, deepest first. Returns how many processes were ended.
    pub fn stop(&mut self, target: &str) -> usize {
        let Some(info) = self.scan().remove(target) else {
            return 0;
        };
        let children = self.children();
        self.kill_tree(Pid::from_u32(info.supervisor_pid), &children)
    }

    /// Each process's children, from the last refresh.
    fn children(&self) -> HashMap<Pid, Vec<Pid>> {
        real_children(
            self.sys
                .processes()
                .iter()
                .map(|(pid, p)| (*pid, p.parent(), p.start_time())),
        )
    }

    /// End `root` (the supervisor first, so it can't restart anything), then every process it
    /// started, deepest first. Returns how many were ended.
    fn kill_tree(&self, root: Pid, children: &HashMap<Pid, Vec<Pid>>) -> usize {
        // the whole tree before killing anything (each process looked up once, not every
        // process once per level)
        let mut tree = vec![root];
        let mut seen: std::collections::HashSet<Pid> = [root].into();
        let mut i = 0;
        while i < tree.len() {
            for kid in children.get(&tree[i]).into_iter().flatten() {
                if seen.insert(*kid) {
                    tree.push(*kid);
                }
            }
            i += 1;
        }
        let mut n = 0;
        if self.sys.process(root).is_some_and(|p| p.kill()) {
            n += 1;
        }
        for pid in tree.iter().skip(1).rev() {
            if self.sys.process(*pid).is_some_and(|p| p.kill()) {
                n += 1;
            }
        }
        n
    }

    /// Stop every running pane of a space (or everything with `None`): one look at the
    /// processes for all of them (it was one per pane).
    pub fn stop_space(&mut self, space: Option<&str>) -> usize {
        let roots: Vec<Pid> = self
            .scan()
            .into_iter()
            .filter(|(t, _)| space.is_none_or(|s| t.split('/').next() == Some(s)))
            .map(|(_, l)| Pid::from_u32(l.supervisor_pid))
            .collect();
        let children = self.children();
        roots
            .into_iter()
            .map(|r| self.kill_tree(r, &children))
            .sum()
    }
}

/// End the process `pid` and the ones it started, only if it is still the program `name`
/// (an id saved earlier may belong to something else by now). Returns how many ended.
pub fn kill_program_tree(pid: u32, name: &str) -> usize {
    let Ok(mut live) = Live::new() else {
        return 0;
    };
    live.sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let root = Pid::from_u32(pid);
    let same = live
        .sys
        .process(root)
        .is_some_and(|p| p.name().to_string_lossy().eq_ignore_ascii_case(name));
    if !same {
        return 0;
    }
    let children = live.children();
    live.kill_tree(root, &children)
}

/// End a child of this process that hasn't been waited for (so its id can't be anyone else's)
/// and everything it started. Returns how many ended.
pub fn kill_child_tree(pid: u32) -> usize {
    let Ok(mut live) = Live::new() else {
        return 0;
    };
    live.refresh();
    let children = live.children();
    live.kill_tree(Pid::from_u32(pid), &children)
}

/// Is the AgentDeck window open (for this user)? The console host is the same program with
/// `--host` and outlives the window, so it doesn't count: a request left for it is never read.
pub fn app_running() -> bool {
    let Ok(mut sys) = System::new() else {
        return false;
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .without_tasks(),
    );
    let me = std::process::id();
    sys.processes().iter().any(|(pid, p)| {
        pid.as_u32() != me
            && p.name()
                .to_string_lossy()
                .eq_ignore_ascii_case(crate::util::APP_EXE)
            && !p.cmd().iter().any(|a| a == "--host")
    })
}

/// Each process's children from (pid, parent pid, start time). Windows keeps a process's
/// parent id after the parent ends and reuses ids, so a program started long ago by a
/// process that has since exited can name a newer, unrelated process (a pane's supervisor)
/// as its parent. A child never starts before its parent: those orphans are left out, or
/// stopping a pane would end them too (it ended Docker Desktop once).
fn real_children(
    procs: impl IntoIterator<Item = (Pid, Option<Pid>, u64)>,
) -> HashMap<Pid, Vec<Pid>> {
    let procs: Vec<_> = procs.into_iter().collect();
    let started: HashMap<Pid, u64> = procs.iter().map(|(pid, _, at)| (*pid, *at)).collect();
    let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
    for (pid, parent, at) in procs {
        let Some(parent) = parent else { continue };
        if parent == pid || started.get(&parent).is_some_and(|p| at < *p) {
            continue;
        }
        children.entry(parent).or_default().push(pid);
    }
    children
}

/// `[…agentdeck(.exe), "exec-pane", "space/pane"]` → "space/pane".
fn exec_pane_target(cmd: &[std::ffi::OsString]) -> Option<String> {
    let first = cmd.first()?.to_string_lossy().to_ascii_lowercase();
    let exe = first.rsplit(['\\', '/']).next().unwrap_or(&first);
    if exe != "agentdeck.exe" && exe != "agentdeck" {
        return None;
    }
    let i = cmd.iter().position(|a| a == "exec-pane")?;
    Some(cmd.get(i + 1)?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn finds_exec_pane_target() {
        let c: Vec<OsString> = ["C:\\x\\agentdeck.exe", "exec-pane", "web/api"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(exec_pane_target(&c).as_deref(), Some("web/api"));
        let c: Vec<OsString> = ["C:\\x\\other.exe", "exec-pane", "web/api"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(exec_pane_target(&c), None);
    }

    #[test]
    fn an_older_process_is_never_a_child() {
        let p = Pid::from_u32;
        // 10 is a pane's supervisor started at 1000; 20 is its program. 30 started at 500
        // by a process that exited, whose id was later reused by the supervisor.
        let kids = real_children([
            (p(10), Some(p(1)), 1000),
            (p(20), Some(p(10)), 1001),
            (p(30), Some(p(10)), 500),
            (p(31), Some(p(30)), 501),
        ]);
        assert_eq!(kids.get(&p(10)), Some(&vec![p(20)]));
        // the orphan keeps its own children, but none of them hang under the supervisor
        assert_eq!(kids.get(&p(30)), Some(&vec![p(31)]));
    }

    #[test]
    fn a_pane_belongs_to_the_config_folder_it_runs_with() {
        let env = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        let usual = home_key(Path::new("/home/me/AgentDeck"));
        let other = home_key(Path::new("/tmp/copy"));
        assert_eq!(home_in(&env(&["PATH=/bin"]), &usual), usual);
        assert_eq!(home_in(&env(&["AGENTDECK_HOME="]), &usual), usual);
        assert_eq!(home_in(&env(&["AGENTDECK_HOME=/tmp/copy/"]), &usual), other);
        if cfg!(windows) {
            assert_eq!(
                home_in(&env(&["agentdeck_home=\\TMP\\Copy"]), &usual),
                other
            );
        }
    }

    #[test]
    fn scan_runs() {
        let mut l = Live::new().unwrap();
        let _ = l.scan();
    }
}
