//! The per-pane supervisor that runs inside each terminal tab (`agentdeck exec-pane`).
//!
//! delay → wait for dependencies → pre_start → run → restart per policy.
//! v1 readiness of *other* panes is checked from the outside: `port` and `url` by a TCP
//! connect, `delay` by waiting; `output` checks need the app's supervisor (milestone 2)
//! and are treated as "started".

use crate::launch::{resolve, which, LaunchSpec};
use crate::model::*;
use crate::util::parse_duration;
use crate::validate::resolve_dep;
use anyhow::{bail, Context, Result};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// ssh ends with this when the connection fails or is lost.
const SSH_LINK_LOST: i32 = 255;
/// A connection that stayed up this long was a real one (not one that failed to start).
const LINK_UP: Duration = Duration::from_secs(20);
/// The longest wait between tries to get a lost connection back.
const LINK_RETRY_MAX: Duration = Duration::from_secs(30);
/// A connection back up for this long counts as reconnected (the "reconnecting" marker goes):
/// longer than ssh's ConnectTimeout, so a try still connecting doesn't count.
const LINK_HELD: Duration = Duration::from_secs(15);

/// The marker file (in the ready folder) of a connection pane whose connection is down.
pub fn link_down_name(space: &str, pane: &str) -> String {
    format!("{space}__{pane}.link-down")
}

/// The "reconnecting" marker: set while waiting to reconnect, gone when the pane stops.
struct LinkDown(Option<std::path::PathBuf>);

impl LinkDown {
    fn set(&self) {
        if let Some(m) = &self.0 {
            if let Some(d) = m.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(m, "reconnecting\n");
        }
    }
}

impl Drop for LinkDown {
    fn drop(&mut self) {
        if let Some(m) = &self.0 {
            let _ = std::fs::remove_file(m);
        }
    }
}

/// A pane that is a connection (a port forward, or ssh that keeps its program alive with tmux):
/// after a run of it ended with `code` after `ran`, is that a lost connection to get back?
/// Only if it had been up (or a try to get it back was already going on); a connection that never
/// came up (wrong host, key refused) follows the normal restart policy and its limit.
/// Returns (reconnect, still waiting for the connection to come back).
pub(crate) fn link_step(code: i32, ran: Duration, waiting: bool) -> (bool, bool) {
    if code == SSH_LINK_LOST && (waiting || ran >= LINK_UP) {
        (true, true)
    } else {
        (false, false)
    }
}

pub struct Supervisor<'a> {
    pub cfg: &'a Config,
    pub space: String,
    pub pane: String,
    /// Set by the Ctrl+C handler: the user stopped it, don't restart.
    pub interrupted: Arc<AtomicBool>,
    /// Where the window writes "ready" markers for `ready.output` (None = treat as started).
    pub ready_dir: Option<std::path::PathBuf>,
    pub log: &'a dyn Fn(&str),
}

impl Supervisor<'_> {
    pub fn run(&self) -> Result<i32> {
        let spec = resolve(self.cfg, &self.space, &self.pane)?;
        let pane = self
            .cfg
            .space(&self.space)
            .and_then(|s| s.pane(&self.pane))
            .context("pane vanished")?;
        let st = &pane.startup;

        let delay = parse_duration(&st.delay).map_err(anyhow::Error::msg)?;
        if !delay.is_zero() {
            (self.log)(&format!("waiting {} before start", st.delay));
            self.sleep(delay)?;
        }
        self.wait_for_dependencies(st)?;

        if let Some(pre) = &st.pre_start {
            (self.log)(&format!("pre_start: {}", pre.join(" ")));
            let code = self.spawn_wait(&spec, pre)?;
            if code != 0 {
                bail!("pre_start exited with {code}; not starting");
            }
        }

        let mut restarts: Vec<Instant> = Vec::new();
        let base_wait = parse_duration(&st.restart_delay).map_err(anyhow::Error::msg)?;
        let mut wait = base_wait;
        let window = parse_duration(&st.restart_window).map_err(anyhow::Error::msg)?;
        // a connection pane (a port forward, or ssh keeping its program alive in tmux) gets a lost
        // connection back, for as long as it takes: a laptop that slept has no network for a while
        let link = pane.forward.is_some()
            || pane
                .remote
                .as_ref()
                .is_some_and(|r| r.persist && r.ssh.is_some());
        let mut waiting_for_link = false;
        // while the connection is down, a marker the window shows as "reconnecting"
        let down = LinkDown(
            self.ready_dir
                .as_ref()
                .filter(|_| link)
                .map(|d| d.join(link_down_name(&self.space, &self.pane))),
        );
        let attempt = Arc::new(std::sync::atomic::AtomicU64::new(0));
        loop {
            let started = Instant::now();
            // a new try: the marker goes once the connection has held for a few seconds
            let n = attempt.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(m) = down.0.clone().filter(|m| m.exists()) {
                let attempt = attempt.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(LINK_HELD);
                    if attempt.load(Ordering::SeqCst) == n {
                        let _ = std::fs::remove_file(m);
                    }
                });
            }
            let code = self.spawn_wait(&spec, &spec.argv)?;
            attempt.fetch_add(1, Ordering::SeqCst);
            if self.interrupted.load(Ordering::SeqCst) {
                (self.log)("stopped by user");
                return Ok(code);
            }
            if link {
                let ran = started.elapsed();
                let (again, still) = link_step(code, ran, waiting_for_link);
                waiting_for_link = still;
                if again {
                    // it was up and now is not: not a failure, no limit; the wait grows to 30 s
                    if ran >= LINK_UP {
                        wait = base_wait;
                    }
                    (self.log)(&format!(
                        "connection lost; reconnecting in {:.0}s",
                        wait.as_secs_f64()
                    ));
                    down.set();
                    self.sleep(wait)?;
                    wait = wait
                        .mul_f64(st.restart_backoff.max(1.0))
                        .min(LINK_RETRY_MAX);
                    continue;
                }
            }
            let should = match st.restart {
                // a connection that keeps its program alive should come back after an error too
                Restart::Never if link => code != 0,
                Restart::Never => false,
                Restart::OnFailure => code != 0,
                Restart::Always => true,
            };
            if !should {
                return Ok(code);
            }
            // a run that lasted longer than the window resets the backoff
            if started.elapsed() > window {
                restarts.clear();
                wait = parse_duration(&st.restart_delay).map_err(anyhow::Error::msg)?;
            }
            restarts.retain(|t| t.elapsed() <= window);
            if restarts.len() as u32 >= st.max_restarts {
                (self.log)(&format!(
                    "exited with {code}; {} restarts within {} — giving up",
                    restarts.len(),
                    st.restart_window
                ));
                return Ok(code);
            }
            restarts.push(Instant::now());
            (self.log)(&format!(
                "exited with {code}; restarting in {:.1}s ({}/{})",
                wait.as_secs_f64(),
                restarts.len(),
                st.max_restarts
            ));
            self.sleep(wait)?;
            wait = wait
                .mul_f64(st.restart_backoff)
                .min(Duration::from_secs(300));
        }
    }

    fn wait_for_dependencies(&self, st: &PaneStartup) -> Result<()> {
        if st.depends_on.is_empty() {
            return Ok(());
        }
        let timeout = parse_duration(&st.timeout).map_err(anyhow::Error::msg)?;
        let deadline = Instant::now() + timeout;
        for dep in &st.depends_on {
            let (ds, dp) = resolve_dep(self.cfg, &self.space, dep)
                .with_context(|| format!("dependency '{dep}' not found"))?;
            let Some(ready) = self
                .cfg
                .space(&ds)
                .and_then(|s| s.pane(&dp))
                .and_then(|p| p.startup.ready.clone())
            else {
                (self.log)(&format!("{ds}/{dp} has no ready check; not waiting for it"));
                continue;
            };
            if st.wait_for == WaitFor::Started && ready.delay.is_some() {
                continue;
            }
            (self.log)(&format!("waiting for {ds}/{dp} to be ready…"));
            if let Some(d) = &ready.delay {
                self.sleep(parse_duration(d).map_err(anyhow::Error::msg)?)?;
                continue;
            }
            if ready.output.is_some() {
                let Some(dir) = &self.ready_dir else {
                    (self.log)(&format!(
                        "{ds}/{dp}: output checks need the AgentDeck window; treating as started"
                    ));
                    continue;
                };
                let marker = dir.join(format!("{ds}__{dp}"));
                loop {
                    if marker.exists() {
                        (self.log)(&format!("{ds}/{dp} is ready"));
                        break;
                    }
                    if Instant::now() >= deadline {
                        bail!(
                            "timed out after {} waiting for {ds}/{dp} output",
                            st.timeout
                        );
                    }
                    self.sleep(Duration::from_millis(300))?;
                }
                continue;
            }
            let addr = match (&ready.port, &ready.url) {
                // both IPv4 and IPv6: dev servers on "localhost" often listen only on [::1]
                (Some(p), _) => format!("localhost:{p}"),
                (None, Some(u)) => {
                    host_port(u).with_context(|| format!("can't read host:port from '{u}'"))?
                }
                _ => continue,
            };
            loop {
                if tcp_open(&addr) {
                    (self.log)(&format!("{ds}/{dp} is ready"));
                    break;
                }
                if Instant::now() >= deadline {
                    bail!(
                        "timed out after {} waiting for {ds}/{dp} ({addr})",
                        st.timeout
                    );
                }
                self.sleep(Duration::from_millis(500))?;
            }
        }
        Ok(())
    }

    fn spawn_wait(&self, spec: &LaunchSpec, argv: &[String]) -> Result<i32> {
        let Some(first) = argv.first() else {
            bail!("nothing to run (a browser pane opens in the window)");
        };
        let program = which(first, &spec.cwd)
            .with_context(|| format!("'{}' was not found on PATH", argv[0]))?;
        let mut cmd = Command::new(&program);
        cmd.args(&argv[1..]).current_dir(&spec.cwd).envs(&spec.env);
        for (name, cred) in &spec.secret_env {
            cmd.env(
                name,
                crate::secrets::read(cred)
                    .with_context(|| format!("secret '{cred}' for {name}"))?,
            );
        }
        let status = cmd
            .status()
            .with_context(|| format!("starting {} in {}", program.display(), spec.cwd.display()))?;
        Ok(status.code().unwrap_or(-1))
    }

    fn sleep(&self, d: Duration) -> Result<()> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.interrupted.load(Ordering::SeqCst) {
                bail!("stopped by user");
            }
            std::thread::sleep((end - Instant::now()).min(Duration::from_millis(200)));
        }
        Ok(())
    }
}

fn tcp_open(addr: &str) -> bool {
    addr.to_socket_addrs()
        .ok()
        .into_iter()
        .flatten()
        .any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_ok())
}

/// "http://localhost:3000/x" → "localhost:3000"; default ports 80/443.
pub fn host_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    if authority.is_empty() {
        return None;
    }
    if authority.starts_with('[') || authority.contains(':') {
        return Some(authority.to_string());
    }
    let port = if scheme == "https" { 443 } else { 80 };
    Some(format!("{authority}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_ports() {
        assert_eq!(
            host_port("http://localhost:5173/").as_deref(),
            Some("localhost:5173")
        );
        assert_eq!(
            host_port("https://example.com/health").as_deref(),
            Some("example.com:443")
        );
        assert_eq!(
            host_port("http://127.0.0.1").as_deref(),
            Some("127.0.0.1:80")
        );
        assert_eq!(host_port("nope"), None);
    }

    #[test]
    fn the_reconnecting_marker_goes_with_the_supervisor() {
        let m = std::env::temp_dir().join(format!("adk-link-{}", std::process::id()));
        let d = LinkDown(Some(m.clone()));
        d.set();
        assert!(m.exists());
        drop(d);
        assert!(!m.exists());
        assert_eq!(link_down_name("web", "box"), "web__box.link-down");
    }

    #[test]
    fn restarts_on_failure_then_gives_up() {
        let cfg: Config = toml::from_str(
            &r#"
            [[spaces]]
            id = "s"
            [[spaces.panes]]
            id = "p"
            kind = "server"
            command = COMMAND
            startup = { restart = "on-failure", restart_delay = "10ms", max_restarts = 2 }
        "#
            .replace(
                "COMMAND",
                if cfg!(windows) {
                    r#"["cmd", "/c", "exit 3"]"#
                } else {
                    r#"["sh", "-c", "exit 3"]"#
                },
            ),
        )
        .unwrap();
        let lines = std::cell::RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(s.to_string());
        let sup = Supervisor {
            cfg: &cfg,
            space: "s".into(),
            pane: "p".into(),
            interrupted: Arc::new(AtomicBool::new(false)),
            ready_dir: None,
            log: &log,
        };
        assert_eq!(sup.run().unwrap(), 3);
        let l = lines.borrow();
        assert_eq!(
            l.iter().filter(|x| x.contains("restarting")).count(),
            2,
            "{l:?}"
        );
        assert!(l.last().unwrap().contains("giving up"));
    }

    #[test]
    fn a_connection_that_was_up_and_dropped_is_got_back_but_one_that_never_came_up_is_not() {
        let up = Duration::from_secs(60);
        let quick = Duration::from_secs(2);
        // it ran for a while, then ssh said the link is lost
        assert_eq!(link_step(255, up, false), (true, true));
        // and the tries that follow (no network yet) fail at once, but we are still waiting for it
        assert_eq!(link_step(255, quick, true), (true, true));
        // never came up: wrong host, key refused: the normal policy and its limit
        assert_eq!(link_step(255, quick, false), (false, false));
        // another end of the program: not a lost link
        assert_eq!(link_step(1, up, true), (false, false));
        assert_eq!(link_step(0, up, false), (false, false));
    }
}
