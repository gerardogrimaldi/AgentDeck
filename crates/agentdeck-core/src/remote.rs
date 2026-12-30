//! Remote places a pane can run in: SSH hosts from ~/.ssh/config, and WSL distributions.

use std::path::Path;

/// Host aliases in ~/.ssh/config (wildcard patterns left out), in file order.
pub fn ssh_hosts() -> Vec<String> {
    dirs::home_dir()
        .map(|h| h.join(".ssh").join("config"))
        .map(|p| hosts_in(&p, 0))
        .unwrap_or_default()
}

fn hosts_in(path: &Path, depth: u8) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let (key, rest) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, r)) => (
                k,
                r.trim_start_matches(|c: char| c.is_whitespace() || c == '='),
            ),
            None => continue,
        };
        if key.eq_ignore_ascii_case("host") {
            for h in rest.split_whitespace() {
                if !h.contains(['*', '?', '!']) && !out.iter().any(|o| o == h) {
                    out.push(h.to_string());
                }
            }
        } else if key.eq_ignore_ascii_case("include") && depth < 3 {
            // relative includes are relative to ~/.ssh; globs are not expanded
            for inc in rest.split_whitespace().filter(|i| !i.contains('*')) {
                let p = crate::util::expand(inc);
                let p = Path::new(&p);
                let p = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    path.parent().unwrap_or(Path::new(".")).join(p)
                };
                for h in hosts_in(&p, depth + 1) {
                    if !out.contains(&h) {
                        out.push(h);
                    }
                }
            }
        }
    }
    out
}

/// A tmux session running on a machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub name: String,
    pub attached: bool,
    pub windows: u32,
    /// What runs in it now, and where.
    pub command: String,
    pub path: String,
}

/// What asking a machine found.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    /// Signed in; its tmux sessions (maybe none).
    Sessions(Vec<Session>),
    /// Signed in, but tmux is not installed there.
    NoTmux,
    /// Couldn't sign in without asking, or couldn't get there: what ssh said.
    Failed(String),
}

const NO_TMUX: &str = "__agentdeck_no_tmux__";

/// Sign in (never asking anything: keys or an agent) and list the tmux sessions. Takes up to
/// about 20 seconds; call it off the window's thread.
pub fn probe(m: &crate::model::Machine) -> Probe {
    use std::process::{Command, Stdio};
    let mut c = Command::new("ssh");
    c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8"]);
    c.args(["-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2"]);
    if let Some(p) = m.port {
        c.args(["-p", &p.to_string()]);
    }
    if let Some(i) = &m.identity {
        c.args(["-i", &crate::util::expand(i)]);
    }
    c.arg("--").arg(&m.ssh).arg(format!(
        "command -v tmux >/dev/null 2>&1 || {{ echo {NO_TMUX}; exit 0; }}; \
         tmux list-sessions -F '#{{session_attached}}|#{{session_windows}}|\
         #{{pane_current_command}}|#{{session_name}}|#{{pane_current_path}}' 2>/dev/null; true"
    ));
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    match c.output() {
        Err(e) => Probe::Failed(format!("ssh could not be started: {e}")),
        Ok(o) if !o.status.success() => {
            let err = String::from_utf8_lossy(&o.stderr);
            let last = err.lines().rev().find(|l| !l.trim().is_empty());
            Probe::Failed(last.unwrap_or("ssh failed").trim().to_string())
        }
        Ok(o) => parse_sessions(&String::from_utf8_lossy(&o.stdout)),
    }
}

fn parse_sessions(out: &str) -> Probe {
    if out.lines().any(|l| l.trim() == NO_TMUX) {
        return Probe::NoTmux;
    }
    Probe::Sessions(
        out.lines()
            .filter_map(|l| {
                let mut f = l.trim_end().splitn(5, '|');
                let attached = f.next()?.parse::<u32>().ok()? > 0;
                let windows = f.next()?.parse().ok()?;
                let command = f.next()?.to_string();
                let name = f.next()?.to_string();
                let path = f.next()?.to_string();
                Some(Session {
                    name,
                    attached,
                    windows,
                    command,
                    path,
                })
            })
            .collect(),
    )
}

/// Installed WSL distributions (`wsl -l -q`). Empty when WSL isn't installed.
pub fn wsl_distros() -> Vec<String> {
    let mut c = std::process::Command::new("wsl.exe");
    c.args(["-l", "-q"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW); // CREATE_NO_WINDOW
    }
    let Ok(out) = c.output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    decode(&out.stdout)
        .lines()
        .map(|l| l.trim().trim_matches('\0').to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// Running Docker containers (`docker ps`). Empty when Docker isn't installed or running.
pub fn docker_containers() -> Vec<String> {
    let mut c = std::process::Command::new("docker");
    c.args(["ps", "--format", "{{.Names}}"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW); // CREATE_NO_WINDOW
    }
    let Ok(out) = c.output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// wsl.exe prints UTF-16; newer versions can print UTF-8 (WSL_UTF8=1).
fn decode(b: &[u8]) -> String {
    let utf16 =
        b.len() >= 2 && b.len().is_multiple_of(2) && b.iter().skip(1).step_by(2).all(|x| *x == 0);
    if utf16 {
        let w: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&w)
    } else {
        String::from_utf8_lossy(b).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_config() {
        let dir = std::env::temp_dir().join(format!("adtest-ssh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("extra"), "Host extra-box\n  HostName 10.0.0.9\n").unwrap();
        let cfg = dir.join("config");
        std::fs::write(
            &cfg,
            "Host *\n  ServerAliveInterval 30\nHost web db.prod\n  User deploy\nhost=pi\nInclude extra\nHost web\n",
        )
        .unwrap();
        assert_eq!(hosts_in(&cfg, 0), ["web", "db.prod", "pi", "extra-box"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_tmux_sessions() {
        let out = "Welcome!\n1|2|claude|work|/home/a/app\n0|1|bash|agentdeck-x-y|/tmp/a|b\n";
        let Probe::Sessions(s) = parse_sessions(out) else {
            panic!("sessions")
        };
        assert_eq!(s.len(), 2);
        assert!(s[0].attached && s[0].name == "work" && s[0].windows == 2);
        assert_eq!(s[1].path, "/tmp/a|b");
        assert_eq!(parse_sessions(NO_TMUX), Probe::NoTmux);
    }

    #[test]
    fn decodes_wsl_output() {
        let w: Vec<u8> = "Ubuntu\r\nDebian\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode(&w).lines().collect::<Vec<_>>(), ["Ubuntu", "Debian"]);
    }
}
