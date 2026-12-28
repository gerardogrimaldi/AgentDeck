//! Talking to the console host: the background process (`agentdeck-app --host`) that owns
//! the consoles of embedded panes, so they outlive the window. The window, the CLI and the
//! MCP server all connect to it over a localhost socket, guarded by a random token kept in
//! the config folder (`state/host.json`).
//!
//! Frames: one byte of kind, four bytes of length (little endian), then the data.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Bumped when the frames change; only a host of the same protocol is talked to.
pub const PROTOCOL: u32 = 1;

// frame kinds: client → host
pub const HELLO: u8 = 1;
pub const INPUT: u8 = 2;
pub const RESIZE: u8 = 3;
pub const CLOSE: u8 = 4;
// host → client
pub const OUTPUT: u8 = 10;
pub const EXIT: u8 = 11;
pub const REPLY: u8 = 12;
pub const REPLAYED: u8 = 13;

pub fn write_frame(w: &mut impl Write, kind: u8, data: &[u8]) -> std::io::Result<()> {
    let mut f = Vec::with_capacity(5 + data.len());
    f.push(kind);
    f.extend((data.len() as u32).to_le_bytes());
    f.extend(data);
    w.write_all(&f)?;
    w.flush()
}

pub fn read_frame(r: &mut impl Read) -> std::io::Result<(u8, Vec<u8>)> {
    read_frame_max(r, 64 * 1024 * 1024)
}

/// A frame of at most `max` bytes (the size is checked before anything is set aside for it).
pub fn read_frame_max(r: &mut impl Read, max: usize) -> std::io::Result<(u8, Vec<u8>)> {
    let mut h = [0u8; 5];
    r.read_exact(&mut h)?;
    let len = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if len > max {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut data = vec![0u8; len];
    r.read_exact(&mut data)?;
    Ok((h[0], data))
}

/// Where the running host listens (`state/host.json`).
#[derive(Serialize, Deserialize, Clone)]
pub struct Info {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub protocol: u32,
}

pub fn info_path(home: &Path) -> PathBuf {
    home.join("state").join("host.json")
}

/// The first frame of every connection: what the client wants.
#[derive(Serialize, Deserialize, Default)]
pub struct Hello {
    pub token: String,
    pub op: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub cols: u16,
    #[serde(default)]
    pub rows: u16,
    /// "input": the bytes to type. "read": unused.
    #[serde(default)]
    pub data: String,
    /// "read": how many lines from the end (0 = all).
    #[serde(default)]
    pub lines: u32,
    /// "input": the text is a paste (several lines): bracketed when the program asked for
    /// that, so an agent's prompt takes it as one message.
    #[serde(default)]
    pub paste: bool,
}

/// A console the host keeps.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Listed {
    pub target: String,
    pub exit: Option<i32>,
    /// Milliseconds since it last printed anything.
    #[serde(default)]
    pub quiet_ms: u64,
    /// Milliseconds since it started.
    #[serde(default)]
    pub age_ms: u64,
    /// A window is showing it.
    #[serde(default)]
    pub shown: bool,
}

pub fn read_info(home: &Path) -> Option<Info> {
    std::fs::read_to_string(info_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|i: &Info| i.protocol == PROTOCOL)
}

/// Open a connection and send the hello (the token is filled in here).
pub fn connect(info: &Info, hello: Hello) -> Result<TcpStream> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], info.port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800))?;
    s.set_nodelay(true).ok();
    let hello = Hello {
        token: info.token.clone(),
        ..hello
    };
    write_frame(&mut s, HELLO, &serde_json::to_vec(&hello)?)?;
    Ok(s)
}

/// One question, one answer.
pub fn ask(info: &Info, hello: Hello) -> Result<Vec<u8>> {
    let mut s = connect(info, hello)?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let (kind, data) = read_frame(&mut s)
        .context("no answer from the console host (an older AgentDeck? restart it)")?;
    if kind != REPLY {
        bail!("unexpected answer from the console host");
    }
    Ok(data)
}

fn op(info: &Info, name: &str) -> Result<Vec<u8>> {
    ask(
        info,
        Hello {
            op: name.into(),
            ..Default::default()
        },
    )
}

/// Stop this process's own input and output from passing to programs it starts. The host
/// lives long: holding the caller's pipe open would make `agentdeck console start … | more`
/// wait until the host ends.
#[cfg(windows)]
pub fn keep_std_handles() {
    use std::ffi::c_void;
    unsafe extern "system" {
        fn GetStdHandle(n: u32) -> *mut c_void;
        fn SetHandleInformation(h: *mut c_void, mask: u32, flags: u32) -> i32;
    }
    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE; HANDLE_FLAG_INHERIT = 1
    for n in [-10i32, -11, -12] {
        // SAFETY: plain Win32 calls on this process's own standard handles
        unsafe {
            let h = GetStdHandle(n as u32);
            if !h.is_null() && h as isize != -1 {
                SetHandleInformation(h, 1, 0);
            }
        }
    }
}

/// The running host, if there is one (never starts it).
pub fn running(home: &Path) -> Option<Info> {
    let info = read_info(home)?;
    op(&info, "ping").ok().map(|_| info)
}

/// The running host, started from `app_exe --host` if needed.
pub fn ensure(home: &Path, app_exe: &Path) -> Result<Info> {
    if let Some(i) = running(home) {
        return Ok(i);
    }
    let mut c = std::process::Command::new(app_exe);
    c.arg("--host");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // its own process group, no console window
        c.creation_flags(crate::util::CREATE_NEW_PROCESS_GROUP | crate::util::CREATE_NO_WINDOW);
    }
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    keep_std_handles();
    c.spawn().context("starting the console host")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        // the one started here, or another that started at the same moment and won (the window
        // and an agent can both start one): either answers
        if let Some(i) = read_info(home) {
            if op(&i, "ping").is_ok() {
                return Ok(i);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("the console host did not start")
}

/// Consoles the host is keeping (empty when no host runs).
pub fn list(home: &Path) -> Vec<Listed> {
    // asking for the list answers whether it runs too (no ping first: one connection, not two)
    read_info(home)
        .and_then(|i| op(&i, "list").ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// End every console and the host.
pub fn shutdown(home: &Path) {
    if let Some(i) = read_info(home) {
        let _ = op(&i, "shutdown");
    }
}

/// An answer that is either Ok(T) or an error message.
#[derive(Serialize, Deserialize)]
pub enum Answer<T> {
    Ok(T),
    Err(String),
}

impl<T> Answer<T> {
    pub fn into_result(self) -> Result<T> {
        match self {
            Answer::Ok(t) => Ok(t),
            Answer::Err(e) => bail!(e),
        }
    }
}

fn host(home: &Path) -> Result<Info> {
    running(home).context("AgentDeck's consoles are not running (open AgentDeck first)")
}

fn answer<T: serde::de::DeserializeOwned>(info: &Info, hello: Hello) -> Result<T> {
    let d = ask(info, hello)?;
    serde_json::from_slice::<Answer<T>>(&d)
        .context("unexpected answer from the console host")?
        .into_result()
}

/// What a console shows: its last `lines` lines (0 = everything kept), as plain text. A console
/// that isn't running any more (its tab closed, AgentDeck restarted) gives what it showed when
/// it ended, kept for that; with nothing kept, the error says it isn't running and how its last
/// run ended (from the log).
pub fn read(home: &Path, target: &str, lines: u32) -> Result<String> {
    // "it isn't running" is either the host saying there's no such console, or no host at
    // all (AgentDeck closed); any other failure (the host not answering…) is said as it is
    let host_down = match host(home) {
        Ok(h) => {
            match answer::<String>(
                &h,
                Hello {
                    op: "read".into(),
                    target: target.into(),
                    // the screen's bottom rows can be empty (output near the top): ask for more,
                    // then keep the last `lines` that have something on them
                    lines: lines.saturating_mul(2).max(lines + 200),
                    ..Default::default()
                },
            ) {
                Ok(t) => return Ok(screen_tail(&t, lines)),
                Err(e) if !e.to_string().starts_with("no console") => return Err(e),
                Err(_) => None,
            }
        }
        Err(e) => Some(e),
    };
    if let Some(kept) = ended_text(home, target) {
        return Ok(last_lines(&kept, lines));
    }
    match (last_end(home, target), host_down) {
        (Some(how), _) => bail!("{target} isn't running: {how}"),
        (None, Some(e)) => Err(e),
        (None, None) => bail!(
            "{target} isn't running, and AgentDeck's log has no run of it (is the name right? `agentdeck console list` shows the consoles)"
        ),
    }
}

/// Where a console's last screen is kept when its program ends.
pub fn ended_path(home: &Path, target: &str) -> std::path::PathBuf {
    home.join("state")
        .join("ended")
        .join(format!("{}.txt", target.replace(['/', '\\', ':'], "__")))
}

/// Keep what a console showed when its program ended (read gives it once the console is gone).
pub fn save_ended(home: &Path, target: &str, code: i32, text: &str) {
    let p = ended_path(home, target);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let head = format!(
        "[agentdeck] {target} isn't running: it ended {when} with exit code {code}. What it showed last:\n"
    );
    let _ = std::fs::write(&p, head + text.trim_end() + "\n");
}

/// The kept last screen of a console that ended (a run started since replaces it: see
/// `forget_ended`).
fn ended_text(home: &Path, target: &str) -> Option<String> {
    std::fs::read_to_string(ended_path(home, target)).ok()
}

/// A new run of the console started: its old last screen is no longer what it shows.
pub fn forget_ended(home: &Path, target: &str) {
    let _ = std::fs::remove_file(ended_path(home, target));
}

/// The header line and the last `n` lines of a kept screen (0 = all).
/// The last `n` lines of a live screen that has blank rows at the bottom (all of it for 0).
fn screen_tail(text: &str, n: u32) -> String {
    let all: Vec<&str> = text.trim_end().lines().collect();
    let from = if n == 0 {
        0
    } else {
        all.len().saturating_sub(n as usize)
    };
    all[from..].join("\n") + "\n"
}

fn last_lines(kept: &str, n: u32) -> String {
    let mut it = kept.lines();
    let head = it.next().unwrap_or_default();
    let rest: Vec<&str> = it.collect();
    let from = if n == 0 {
        0
    } else {
        rest.len().saturating_sub(n as usize)
    };
    std::iter::once(head)
        .chain(rest[from..].iter().copied())
        .collect::<Vec<_>>()
        .join("\n")
}

/// How a console's last run ended, from AgentDeck's log ("ended 2026-12-23 16:15:15 with exit
/// code -1"); None when the log has nothing on it.
fn last_end(home: &Path, target: &str) -> Option<String> {
    let tag = format!("[{target}] ");
    let lines = crate::log::tail(home, 4000);
    let started = format!("[{target}] {target} ");
    for l in lines.iter().rev() {
        if let Some(rest) = l.split_once(&tag).map(|(_, r)| r) {
            if let Some(code) = rest.strip_prefix("ended with exit code ") {
                let when = l.get(..19).unwrap_or_default();
                return Some(format!("it ended {when} with exit code {}", code.trim()));
            }
            if l.contains(&started) {
                return Some("it was started but its end wasn't logged".into());
            }
        }
    }
    None
}

/// Start the host's phone page again (it replaces the run before). Fails with no host, or a
/// host from before this command (it closes the connection without an answer).
pub fn phone_restart(home: &Path) -> Result<()> {
    let info = running(home).context("the console host isn't running")?;
    op(&info, "phone-restart")?;
    Ok(())
}

/// Type into a console, as if from the keyboard.
pub fn input(home: &Path, target: &str, data: &str) -> Result<()> {
    answer(
        &host(home)?,
        Hello {
            op: "input".into(),
            target: target.into(),
            data: data.into(),
            ..Default::default()
        },
    )
}

/// End a console's program and forget it (no-op when there's no such console).
pub fn close(home: &Path, target: &str) -> Result<()> {
    let Some(info) = running(home) else {
        return Ok(());
    };
    answer(
        &info,
        Hello {
            op: "close".into(),
            target: target.into(),
            ..Default::default()
        },
    )
}

/// Type `text` into a console (several lines go in as one paste), then press Enter a moment
/// later when `enter` (an agent's prompt takes Enter right after the text as part of it).
pub fn send(home: &Path, target: &str, text: &str, enter: bool) -> Result<()> {
    if !text.is_empty() {
        let text = text.replace("\r\n", "\n");
        let text = text.trim_end_matches('\n');
        answer::<()>(
            &host(home)?,
            Hello {
                op: "input".into(),
                target: target.into(),
                data: text.into(),
                paste: text.contains('\n'),
                ..Default::default()
            },
        )?;
    }
    if enter {
        if !text.is_empty() {
            std::thread::sleep(Duration::from_millis(400));
        }
        input(home, target, "\r")?;
    }
    Ok(())
}

/// The session a Claude pane had last (kept in `state/claude_sessions.json`), as what to give
/// `claude --resume`: its name when it has a unique one, else its id. Only for a Claude pane
/// with no `resume` of its own, and only while the session's file still exists.
pub fn last_claude_session(home: &Path, cfg: &crate::Config, target: &str) -> Option<String> {
    let (space, pane) = target.split_once('/')?;
    let a = cfg.space(space)?.pane(pane)?.agent.as_ref()?;
    if a.resume.is_some()
        || !matches!(
            a.kind,
            crate::AgentKind::Claude | crate::AgentKind::OllamaClaude
        )
    {
        return None;
    }
    let ids: std::collections::HashMap<String, String> =
        std::fs::read_to_string(home.join("state").join("claude_sessions.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())?;
    let id = ids.get(target)?;
    crate::discover::claude_session_file(id)?;
    Some(crate::discover::claude_resume_arg(id))
}

/// What starting an embedded pane runs: `cli_exe exec-pane target` (resuming the Claude
/// session it had last), and the folder to run it in.
pub fn pane_command(
    home: &crate::Home,
    cfg: &crate::Config,
    target: &str,
    cli_exe: &Path,
) -> Result<(PathBuf, Vec<String>, PathBuf)> {
    let (space, pane) = target
        .split_once('/')
        .context("give a pane as space/pane")?;
    if cfg
        .pane_at(target)
        .is_some_and(|p| p.kind == crate::model::PaneKind::Web)
    {
        bail!("{target} is a browser pane: it opens as a tab of the window (`agentdeck start {target}`)");
    }
    let spec = crate::launch::resolve(cfg, space, pane)?;
    if spec.open_in != crate::OpenIn::Embedded {
        bail!("{target} opens in Windows Terminal, not inside AgentDeck: use `agentdeck start`");
    }
    if !spec.cwd.is_dir() {
        bail!("{target}: folder {} does not exist", spec.cwd.display());
    }
    let _ = std::fs::remove_file(home.ready_marker(target));
    let mut args = vec!["exec-pane".to_string(), target.to_string()];
    if let Some(r) = last_claude_session(&home.dir, cfg, target) {
        args.extend(["--resume".to_string(), r]);
    }
    Ok((cli_exe.to_path_buf(), args, spec.cwd))
}

/// Start an embedded pane of the config in the background host: `cli_exe exec-pane target`
/// in its folder. The window, when open, shows it as a tab.
pub fn start_pane(
    home: &crate::Home,
    cfg: &crate::Config,
    target: &str,
    cli_exe: &Path,
) -> Result<()> {
    let (program, args, cwd) = pane_command(home, cfg, target, cli_exe)?;
    let app = cli_exe.with_file_name(crate::util::APP_EXE);
    start(&home.dir, &app, target, &program, &args, &cwd)
}

/// Start `program args` in `cwd` as the console of `target`, with nobody watching it yet
/// (an open window picks it up as a tab). Fails if that console is already running.
pub fn start(
    home: &Path,
    app_exe: &Path,
    target: &str,
    program: &Path,
    args: &[String],
    cwd: &Path,
) -> Result<()> {
    let info = ensure(home, app_exe)?;
    answer(
        &info,
        Hello {
            op: "start".into(),
            target: target.into(),
            program: program.display().to_string(),
            args: args.to_vec(),
            cwd: cwd.display().to_string(),
            cols: 120,
            rows: 40,
            ..Default::default()
        },
    )
}

/// How a wait ended.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Waited {
    /// Printed nothing for the quiet time (an agent waiting for input, a build done).
    Quiet,
    /// The program ended, with this exit code.
    Exited(i32),
    /// The time limit passed first.
    TimedOut,
}

/// Wait until `target` has printed nothing for `quiet`, or ended, or `limit` passed. The
/// quiet time counts from the call at the earliest, so text just sent has time to land.
pub fn wait(home: &Path, target: &str, quiet: Duration, limit: Duration) -> Result<Waited> {
    let began = Instant::now();
    loop {
        let info = host(home)?;
        let all: Vec<Listed> = serde_json::from_slice(&op(&info, "list")?)?;
        let c = all
            .iter()
            .find(|c| c.target == target)
            .with_context(|| format!("no console {target}"))?;
        if let Some(code) = c.exit {
            return Ok(Waited::Exited(code));
        }
        if began.elapsed() >= quiet && c.quiet_ms >= quiet.as_millis() as u64 {
            return Ok(Waited::Quiet);
        }
        if began.elapsed() >= limit {
            return Ok(Waited::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Keys by name, for `send --key`.
pub fn key(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => "\r",
        "esc" | "escape" => "\x1b",
        "tab" => "\t",
        "ctrl+c" | "ctrl-c" => "\x03",
        "ctrl+d" | "ctrl-d" => "\x04",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "right" => "\x1b[C",
        "left" => "\x1b[D",
        "backspace" => "\x7f",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut v = Vec::new();
        write_frame(&mut v, OUTPUT, b"hello").unwrap();
        write_frame(&mut v, EXIT, &3i32.to_le_bytes()).unwrap();
        let mut r = std::io::Cursor::new(v);
        assert_eq!(read_frame(&mut r).unwrap(), (OUTPUT, b"hello".to_vec()));
        assert_eq!(
            read_frame(&mut r).unwrap(),
            (EXIT, 3i32.to_le_bytes().to_vec())
        );
        assert!(read_frame(&mut r).is_err());
    }

    #[test]
    fn answers() {
        let ok: Answer<String> = serde_json::from_str(r#"{"Ok":"hi"}"#).unwrap();
        assert_eq!(ok.into_result().unwrap(), "hi");
        let bad: Answer<()> = serde_json::from_str(r#"{"Err":"no such console"}"#).unwrap();
        assert!(bad.into_result().is_err());
        assert_eq!(key("Esc"), Some("\x1b"));
        assert_eq!(key("nope"), None);
    }

    #[test]
    fn old_list_still_reads() {
        let l: Vec<Listed> = serde_json::from_str(r#"[{"target":"a/b","exit":null}]"#).unwrap();
        assert_eq!(l[0].quiet_ms, 0);
    }

    #[test]
    fn reads_a_console_that_ended() {
        let home = std::env::temp_dir().join(format!("agentdeck-ended-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        // nothing known: never started
        let e = read(&home, "api/server", 10).unwrap_err().to_string();
        // (no AgentDeck running here: the error says so)
        assert!(e.contains("not running"), "{e}");
        // its end in the log
        crate::log::write(&home, "api/server", "ended with exit code -1");
        let e = read(&home, "api/server", 10).unwrap_err().to_string();
        assert!(e.contains("with exit code -1"), "{e}");
        // its last screen kept: read gives it, with how it ended on top
        save_ended(
            &home,
            "api/server",
            -1,
            "line 1\nline 2\nError: port 3000 in use\n",
        );
        let t = read(&home, "api/server", 2).unwrap();
        assert!(t.starts_with("[agentdeck] api/server isn't running"), "{t}");
        assert!(t.ends_with("line 2\nError: port 3000 in use"), "{t}");
        assert!(!t.contains("line 1"));
        forget_ended(&home, "api/server");
        assert!(read(&home, "api/server", 2).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_screens_tail_skips_its_blank_rows() {
        let screen = "$ echo hi\nhi\n$\n\n\n\n";
        assert_eq!(super::screen_tail(screen, 2), "hi\n$\n");
        assert_eq!(super::screen_tail(screen, 0), "$ echo hi\nhi\n$\n");
    }
}
