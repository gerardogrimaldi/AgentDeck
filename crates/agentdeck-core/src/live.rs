//! What is running right now. Every pane started by AgentDeck runs under an
//! `agentdeck exec-pane <space>/<pane>` supervisor, so finding those processes tells us
//! which panes are live; the supervisor's children are the real programs.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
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
}

impl Live {
    pub fn new() -> anyhow::Result<Live> {
        let sys = System::new().map_err(|e| anyhow::anyhow!("reading the process list: {e:?}"))?;
        Ok(Live { sys })
    }

    fn refresh(&mut self) {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet),
        );
    }

    /// target ("space/pane") → live info, for every pane started by AgentDeck.
    pub fn scan(&mut self) -> BTreeMap<String, PaneLive> {
        self.refresh();
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, p) in self.sys.processes() {
            if let Some(parent) = p.parent() {
                let name = p.name().to_string_lossy().to_ascii_lowercase();
                if name != "conhost.exe" && name != "openconsole.exe" {
                    children.entry(parent).or_default().push(*pid);
                }
            }
        }
        let mut out = BTreeMap::new();
        for (pid, p) in self.sys.processes() {
            let Some(target) = exec_pane_target(p.cmd()) else {
                continue;
            };
            let kids: Vec<u32> = children
                .get(pid)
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
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (pid, p) in self.sys.processes() {
            if let Some(parent) = p.parent() {
                children.entry(parent).or_default().push(*pid);
            }
        }
        children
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

/// Is the AgentDeck window open (for this user)?
pub fn app_running() -> bool {
    let Ok(mut sys) = System::new() else {
        return false;
    };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let me = std::process::id();
    sys.processes().iter().any(|(pid, p)| {
        pid.as_u32() != me
            && p.name()
                .to_string_lossy()
                .eq_ignore_ascii_case("agentdeck-app.exe")
    })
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
    fn scan_runs() {
        let mut l = Live::new().unwrap();
        let _ = l.scan();
    }
}
