//! Consoles that outlive the window. A small background process (`agentdeck-app --host`)
//! owns the console programs; the window connects to it over a localhost socket (guarded by a
//! random token kept in the config folder), replays what each console printed and then
//! streams it live. When the window closes or restarts the consoles can keep running, and
//! the next window picks them up again. The CLI and the MCP server talk to it too (start a
//! console, type into it, read it): see `agentdeck_core::console` for the protocol.

use agentdeck_core::console::{
    info_path, write_frame, Answer, Hello, Info, Listed, CLOSE, HELLO, INPUT, PROTOCOL, RESIZE,
};
pub use agentdeck_core::console::{list, read_frame, shutdown, EXIT, OUTPUT, REPLAYED, REPLY};
use anyhow::{bail, Context, Result};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Output kept per console for a window that (re)connects.
const KEEP: usize = 2 * 1024 * 1024;
/// With no window connected and no console running for this long, the host quits.
const ORPHAN: Duration = Duration::from_secs(10 * 60);

fn random_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    // RandomState is seeded from the OS's random source, once per process and instance
    let mut out = String::new();
    for i in 0..4u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

// ================================================================ host process

/// Recent output, and the window connected (id, stream).
type Out = (Vec<u8>, Option<(u64, TcpStream)>);

struct Console {
    /// The pseudo console; closed (taken) once the program ends, so its conhost.exe ends too
    /// (the output reader then gets its end and lets go: an ended console that stayed open
    /// kept its conhost, and the reader thread, until the host stopped).
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    #[cfg(unix)]
    pid: Option<u32>,
    /// Recent output, and the window connected to it (id, stream) — one lock for both, so
    /// a window that connects gets the replay and then every byte after it, in order.
    out: Mutex<Out>,
    exit: Mutex<Option<i32>>,
    /// When it last printed something, and when it started.
    last_out: Mutex<Instant>,
    started: Instant,
    /// Its size now (columns, rows), for reading its screen, and when it last changed
    /// (Windows redraws the console then: that isn't the program printing).
    size: Mutex<(u16, u16)>,
    resized: Mutex<Option<Instant>>,
    /// The program asked for bracketed paste (ESC[?2004h) and hasn't turned it off.
    bracketed: std::sync::atomic::AtomicBool,
    /// Ended on purpose (its tab closed, a new run, the host stopping): not news for the phones.
    ending: std::sync::atomic::AtomicBool,
    /// Its screen kept up to date, once something (the phone page) has read it: reading it
    /// again is then cheap. Locked after `out`, never before.
    screen: Mutex<Option<crate::terminal::LiveScreen>>,
}

impl Console {
    /// Ended on purpose (its tab closed, a new run, `close` from a command): the program is
    /// killed and the pseudo console closed with it. Killing alone ends only the launcher,
    /// and what it started lives on while anyone (an open window) still holds the console.
    fn end(&self) {
        self.ending.store(true, Ordering::SeqCst);
        // Unix: the output reader still holds the terminal open, so nothing hangs up and a
        // shell under the launcher would stay: end the whole tree while it is still ours
        #[cfg(unix)]
        if self.exit.lock().is_ok_and(|e| e.is_none()) {
            if let Some(pid) = self.pid {
                agentdeck_core::live::kill_child_tree(pid);
            }
        }
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
        let master = self.master.lock().ok().and_then(|mut m| m.take());
        drop(master);
    }

    fn running(&self) -> bool {
        self.exit.lock().map(|e| e.is_none()).unwrap_or(false)
    }
    fn type_in(&self, data: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(data);
            let _ = w.flush();
        }
    }
    fn listed(&self, target: &str) -> Listed {
        Listed {
            target: target.into(),
            exit: self.exit.lock().ok().and_then(|e| *e),
            quiet_ms: self
                .last_out
                .lock()
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0),
            age_ms: self.started.elapsed().as_millis() as u64,
            shown: self.out.lock().map(|o| o.1.is_some()).unwrap_or(false),
        }
    }
    /// Its screen and scrollback as text, the last `lines` lines (0 = all).
    /// The last `lines` lines of its screen and where the cursor is in them, from the screen
    /// kept up to date (made from the recent output the first time, and again when its size
    /// changed).
    fn screen(&self, lines: u32) -> (String, Option<(usize, usize)>) {
        self.with_screen(|s| s.tail(lines.clamp(1, 100_000) as usize))
            .unwrap_or_default()
    }
    /// Its last line with something on it, for the phone's list (asked for every console every
    /// few seconds): from the kept screen if a phone has one open, else from the end of its
    /// recent output, rendered once and dropped (no screen kept for every console).
    fn last_line(&self) -> Option<String> {
        let last = |t: &str| {
            t.lines()
                .rev()
                .map(str::trim)
                .find(|x| !x.is_empty())
                .map(String::from)
        };
        if let Ok(sc) = self.screen.lock() {
            if let Some(s) = sc.as_ref() {
                return last(&s.tail(200).0);
            }
        }
        let size = self.size.lock().map(|s| *s).unwrap_or((120, 40));
        let tail: Vec<u8> = {
            let o = self.out.lock().ok()?;
            let from = o.0.len().saturating_sub(16 * 1024);
            o.0[from..].to_vec()
        };
        last(&crate::terminal::render_text(
            &tail,
            usize::from(size.0),
            usize::from(size.1),
        ))
    }
    /// Like `screen`, with each line's colors (see `LiveScreen::styled_tail`).
    fn styled(&self, lines: u32) -> agentdeck_core::phone::Styled {
        self.with_screen(|s| s.styled_tail(lines.clamp(1, 100_000) as usize))
            .unwrap_or_default()
    }
    /// The screen kept up to date (made from the recent output the first time, and again when
    /// its size changed).
    fn with_screen<R>(&self, f: impl FnOnce(&crate::terminal::LiveScreen) -> R) -> Option<R> {
        let size = self.size.lock().map(|s| *s).unwrap_or((120, 40));
        let o = self.out.lock().ok()?;
        let mut sc = self.screen.lock().ok()?;
        if sc.as_ref().is_none_or(|s| s.size != size) {
            *sc = Some(crate::terminal::LiveScreen::new(&o.0, size.0, size.1));
        }
        drop(o);
        sc.as_ref().map(f)
    }
    fn text(&self, lines: u32) -> String {
        if lines > 0 {
            return self.screen(lines).0;
        }
        let bytes = self.out.lock().map(|o| o.0.clone()).unwrap_or_default();
        let (cols, rows) = self.size.lock().map(|s| *s).unwrap_or((120, 40));
        let all = crate::terminal::render_text(&bytes, cols as usize, rows as usize);
        if lines == 0 {
            return all;
        }
        let v: Vec<&str> = all.lines().collect();
        let from = v.len().saturating_sub(lines as usize);
        v[from..].join("\n") + "\n"
    }
}

struct Host {
    token: String,
    home: PathBuf,
    consoles: Mutex<HashMap<String, Arc<Console>>>,
    /// When a window was last connected to any console.
    last_window: Mutex<Instant>,
    next_id: AtomicU64,
}

/// Run the host (blocks until it shuts down).
pub fn serve(home: &Path) -> Result<()> {
    // another host already answers (two were started at the same moment): it keeps the consoles
    if agentdeck_core::console::running(home).is_some() {
        return Ok(());
    }
    let listener = TcpListener::bind("127.0.0.1:0").context("opening the host socket")?;
    let port = listener.local_addr()?.port();
    let host = Arc::new(Host {
        token: random_token(),
        home: home.to_path_buf(),
        consoles: Mutex::new(HashMap::new()),
        last_window: Mutex::new(Instant::now()),
        next_id: AtomicU64::new(1),
    });
    let info = Info {
        port,
        token: host.token.clone(),
        pid: std::process::id(),
        protocol: PROTOCOL,
    };
    let p = info_path(home);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    // the token in it types into every console: this user's only
    if let Some(d) = p.parent() {
        agentdeck_core::util::only_mine(d, 0o700);
    }
    let tmp = p.with_extension("tmp");
    agentdeck_core::util::write_private(&tmp, &serde_json::to_vec(&info)?)?;
    std::fs::rename(&tmp, &p)?;
    agentdeck_core::log::write(home, "host", &format!("started (pid {})", info.pid));
    // the phone page (a setting, off by default): the host keeps the consoles, so it serves them
    agentdeck_core::phone::run(home.to_path_buf(), Arc::new(PhoneApi(host.clone())));

    // nobody came back for a long time (the window crashed?): end the consoles and quit
    let h2 = host.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(30));
        let attached = h2
            .consoles
            .lock()
            .map(|c| {
                c.values()
                    .any(|x| x.out.lock().map(|o| o.1.is_some()).unwrap_or(false))
            })
            .unwrap_or(false);
        let busy = h2
            .consoles
            .lock()
            .map(|c| c.values().any(|x| x.running()))
            .unwrap_or(false);
        // consoles still running are kept, window or not (closed to keep them, or started
        // from the command line); an empty host with no window goes away
        if attached || busy {
            if let Ok(mut t) = h2.last_window.lock() {
                *t = Instant::now();
            }
        } else if h2
            .last_window
            .lock()
            .map(|t| t.elapsed() > ORPHAN)
            .unwrap_or(false)
        {
            h2.shutdown("nothing running and no window for 10 minutes");
        }
    });

    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        let h = host.clone();
        std::thread::spawn(move || {
            let _ = h.handle(conn);
        });
    }
    Ok(())
}

/// The consoles as the phone page sees them.
struct PhoneApi(Arc<Host>);

impl agentdeck_core::phone::Consoles for PhoneApi {
    fn list(&self) -> Vec<Listed> {
        self.0
            .consoles
            .lock()
            .map(|c| c.iter().map(|(t, x)| x.listed(t)).collect())
            .unwrap_or_default()
    }
    fn text(&self, target: &str, lines: u32) -> Option<String> {
        self.0.get(target).map(|c| c.text(lines))
    }
    fn screen(&self, target: &str, lines: u32) -> Option<(String, Option<(usize, usize)>)> {
        self.0.get(target).map(|c| c.screen(lines))
    }
    fn last_line(&self, target: &str) -> Option<String> {
        self.0.get(target).and_then(|c| c.last_line())
    }
    fn styled(&self, target: &str, lines: u32) -> Option<agentdeck_core::phone::Styled> {
        self.0.get(target).map(|c| c.styled(lines))
    }
    fn input(&self, target: &str, data: &[u8], paste: bool) -> std::result::Result<(), String> {
        let Some(c) = self.0.get(target) else {
            return Err(format!("no console {target}"));
        };
        if !c.running() {
            return Err(format!("{target} has ended"));
        }
        if paste && c.bracketed.load(Ordering::Relaxed) {
            let mut v = b"\x1b[200~".to_vec();
            v.extend_from_slice(
                agentdeck_core::util::paste_safe(&String::from_utf8_lossy(data)).as_bytes(),
            );
            v.extend_from_slice(b"\x1b[201~");
            c.type_in(&v);
        } else if paste {
            let s = String::from_utf8_lossy(data)
                .replace("\r\n", "\r")
                .replace('\n', "\r");
            c.type_in(s.as_bytes());
        } else {
            c.type_in(data);
        }
        Ok(())
    }
    fn paste_image(&self, target: &str, png: &[u8]) -> std::result::Result<(), String> {
        let Some(c) = self.0.get(target) else {
            return Err(format!("no console {target}"));
        };
        if !c.running() {
            return Err(format!("{target} has ended"));
        }
        let (width, height, rgba) = png_rgba(png)?;
        let mut cb = arboard::Clipboard::new().map_err(|e| format!("the clipboard: {e}"))?;
        cb.set_image(arboard::ImageData {
            width,
            height,
            bytes: rgba.into(),
        })
        .map_err(|e| format!("the clipboard: {e}"))?;
        // what Ctrl+V with a picture does in the window: Alt+V, Claude Code's "paste a picture"
        c.type_in(b"\x1bv");
        Ok(())
    }
    fn restart(&self, target: &str) -> std::result::Result<(), String> {
        let home = agentdeck_core::Home::found_at(&self.0.home);
        let cfg = home.load().map_err(|e| format!("{e:#}"))?;
        let cli = agentdeck_core::util::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(agentdeck_core::util::CLI_EXE);
        let (program, args, cwd) = agentdeck_core::console::pane_command(&home, &cfg, target, &cli)
            .map_err(|e| format!("{e:#}"))?;
        // the same size as before, so the program is not redrawn for a new one
        let (cols, rows) = self
            .0
            .get(target)
            .and_then(|c| c.size.lock().ok().map(|s| *s))
            .unwrap_or((120, 32));
        let hello = Hello {
            target: target.into(),
            program: program.display().to_string(),
            args,
            cwd: cwd.display().to_string(),
            cols,
            rows,
            ..Default::default()
        };
        // a new run of the same pane replaces the old console (it ends the old one first)
        self.0
            .spawn(&hello)
            .map(|_| ())
            .map_err(|e| format!("{e:#}"))
    }
}

impl Host {
    fn shutdown(&self, why: &str) -> ! {
        if let Ok(c) = self.consoles.lock() {
            for x in c.values() {
                x.ending.store(true, Ordering::SeqCst);
                if let Ok(mut k) = x.killer.lock() {
                    let _ = k.kill();
                }
            }
        }
        // only remove the info file if it is still ours
        let p = info_path(&self.home);
        if std::fs::read_to_string(&p)
            .ok()
            .and_then(|t| serde_json::from_str::<Info>(&t).ok())
            .is_some_and(|i| i.pid == std::process::id())
        {
            let _ = std::fs::remove_file(&p);
        }
        agentdeck_core::log::write(&self.home, "host", &format!("stopped: {why}"));
        std::process::exit(0)
    }

    fn handle(self: &Arc<Self>, mut conn: TcpStream) -> Result<()> {
        conn.set_nodelay(true).ok();
        // before the token is known good, a caller gets a few seconds and a bounded hello (text
        // to type fits): anything on this PC can connect, and must not hold a thread or memory
        conn.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let (kind, data) = agentdeck_core::console::read_frame_max(&mut conn, 16 * 1024 * 1024)?;
        if kind != HELLO {
            bail!("expected hello");
        }
        let hello: Hello = serde_json::from_slice(&data)?;
        if !agentdeck_core::util::same_secret(&hello.token, &self.token) {
            bail!("wrong token");
        }
        // a window attached to a console stays for hours, quiet in between
        conn.set_read_timeout(None).ok();
        match hello.op.as_str() {
            "ping" => write_frame(&mut conn, REPLY, &serde_json::to_vec(&PROTOCOL)?)?,
            // the window saw the phone page not answering (or it was turned on again)
            "phone-restart" => {
                agentdeck_core::log::write(
                    &self.home,
                    "phone",
                    "restarting the page (asked by the window)",
                );
                agentdeck_core::phone::run(self.home.clone(), Arc::new(PhoneApi(self.clone())));
                write_frame(&mut conn, REPLY, b"true")?;
            }
            "list" => {
                let mut list: Vec<Listed> = self
                    .consoles
                    .lock()
                    .map(|c| c.iter().map(|(t, x)| x.listed(t)).collect())
                    .unwrap_or_default();
                list.sort_by(|a, b| a.target.cmp(&b.target));
                write_frame(&mut conn, REPLY, &serde_json::to_vec(&list)?)?;
            }
            "shutdown" => {
                let _ = write_frame(&mut conn, REPLY, b"true");
                self.shutdown("the window closed");
            }
            "spawn" => {
                let c = match self.spawn(&hello) {
                    Ok(c) => c,
                    Err(e) => {
                        let msg = serde_json::to_vec(&format!("{e:#}"))?;
                        write_frame(&mut conn, REPLY, &msg)?;
                        return Ok(());
                    }
                };
                self.attach(&hello.target, c, conn)?;
            }
            "start" => {
                let live = self.get(&hello.target).is_some_and(|c| c.running());
                let a: Answer<()> = if live {
                    Answer::Err(format!("{} is already running", hello.target))
                } else {
                    match self.spawn(&hello) {
                        Ok(_) => Answer::Ok(()),
                        Err(e) => Answer::Err(format!("{e:#}")),
                    }
                };
                write_frame(&mut conn, REPLY, &serde_json::to_vec(&a)?)?;
            }
            "close" => {
                let c = self
                    .consoles
                    .lock()
                    .ok()
                    .and_then(|mut m| m.remove(&hello.target));
                if let Some(c) = c {
                    c.end();
                }
                write_frame(&mut conn, REPLY, &serde_json::to_vec(&Answer::Ok(()))?)?;
            }
            "read" => {
                let a = match self.get(&hello.target) {
                    Some(c) => Answer::Ok(c.text(hello.lines)),
                    None => Answer::Err(format!("no console {}", hello.target)),
                };
                write_frame(&mut conn, REPLY, &serde_json::to_vec(&a)?)?;
            }
            "input" => {
                let a = match self.get(&hello.target) {
                    Some(c) if c.running() => {
                        if hello.paste && c.bracketed.load(Ordering::Relaxed) {
                            let t = format!(
                                "\x1b[200~{}\x1b[201~",
                                agentdeck_core::util::paste_safe(&hello.data)
                            );
                            c.type_in(t.as_bytes());
                        } else if hello.paste {
                            c.type_in(hello.data.replace('\n', "\r").as_bytes());
                        } else {
                            c.type_in(hello.data.as_bytes());
                        }
                        Answer::Ok(())
                    }
                    Some(_) => Answer::Err(format!("{} has ended", hello.target)),
                    None => Answer::Err(format!("no console {}", hello.target)),
                };
                write_frame(&mut conn, REPLY, &serde_json::to_vec(&a)?)?;
            }
            "attach" => match self.get(&hello.target) {
                Some(c) => self.attach(&hello.target, c, conn)?,
                None => write_frame(&mut conn, REPLY, b"\"no such console\"")?,
            },
            _ => bail!("unknown op"),
        }
        Ok(())
    }

    fn get(&self, target: &str) -> Option<Arc<Console>> {
        self.consoles
            .lock()
            .ok()
            .and_then(|m| m.get(target).cloned())
    }

    fn spawn(self: &Arc<Self>, h: &Hello) -> Result<Arc<Console>> {
        // a new run: what the last one showed when it ended is old news
        agentdeck_core::console::forget_ended(&self.home, &h.target);
        // a new run of the same pane replaces the old console
        if let Some(old) = self
            .consoles
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&h.target))
        {
            old.end();
        }
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows: h.rows.max(3),
                cols: h.cols.max(10),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut cmd = CommandBuilder::new(&h.program);
        cmd.args(&h.args);
        cmd.cwd(&h.cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        // which console this is, so a program in it can name itself to `agentdeck console`
        cmd.env("AGENTDECK_CONSOLE", &h.target);
        let mut child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        drop(pair.slave);
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let c = Arc::new(Console {
            killer: Mutex::new(child.clone_killer()),
            #[cfg(unix)]
            pid: child.process_id(),
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(writer),
            out: Mutex::new((Vec::new(), None)),
            exit: Mutex::new(None),
            last_out: Mutex::new(Instant::now()),
            started: Instant::now(),
            size: Mutex::new((h.cols.max(10), h.rows.max(3))),
            resized: Mutex::new(None),
            ending: std::sync::atomic::AtomicBool::new(false),
            bracketed: Default::default(),
            screen: Mutex::new(None),
        });
        if let Ok(mut m) = self.consoles.lock() {
            m.insert(h.target.clone(), c.clone());
        }
        // output: keep the tail, pass it on to the window
        // only a weak hold: while this thread waits for output, a console that was closed (its
        // tab, a new run) is freed, which closes its pseudo console, ends its conhost.exe, and
        // ends this read. A strong hold kept every console ever run alive until the host ended.
        let weak = Arc::downgrade(&c);
        let (home2, target2) = (self.home.clone(), h.target.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            // with no window showing this console, its own notifications (Claude Code's, OSC 9 /
            // 777) go to the phones from here; while a window shows it, the window does that
            let mut scanner = crate::osc_notify::Scanner::default();
            let mut pushed: Option<Instant> = None;
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let Some(c2) = weak.upgrade() else { break };
                let redraw = c2
                    .resized
                    .lock()
                    .ok()
                    .and_then(|r| *r)
                    .is_some_and(|r| r.elapsed() < Duration::from_millis(600));
                if !redraw {
                    if let Ok(mut t) = c2.last_out.lock() {
                        *t = Instant::now();
                    }
                }
                if let Some(on) = bracketed_paste(&buf[..n]) {
                    c2.bracketed.store(on, Ordering::Relaxed);
                }
                let notes = scanner.feed(&buf[..n]);
                let watched = c2.out.lock().map(|o| o.1.is_some()).unwrap_or(true);
                if !notes.is_empty()
                    && !watched
                    && pushed.is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
                {
                    pushed = Some(Instant::now());
                    let (title, body) = notes.last().cloned().unwrap_or_default();
                    let msg = match (title.is_empty(), body.is_empty()) {
                        (true, _) => body,
                        (false, true) => title,
                        (false, false) => format!("{title}: {body}"),
                    };
                    push_from_host(&home2, &target2, &msg);
                }
                let Ok(mut o) = c2.out.lock() else { break };
                o.0.extend_from_slice(&buf[..n]);
                if let Ok(mut sc) = c2.screen.lock() {
                    if let Some(sc) = sc.as_mut() {
                        sc.feed(&buf[..n]);
                    }
                }
                if o.0.len() > KEEP {
                    // drop the oldest quarter, up to a line end (not inside an escape code)
                    let cut = o.0.len() - KEEP * 3 / 4;
                    let at = o.0[cut..]
                        .iter()
                        .position(|b| *b == b'\n')
                        .map(|i| cut + i + 1)
                        .unwrap_or(cut);
                    o.0.drain(..at);
                }
                let gone = match &mut o.1 {
                    Some((_, s)) => write_frame(s, OUTPUT, &buf[..n]).is_err(),
                    None => false,
                };
                if gone {
                    o.1 = None;
                }
                // nobody watching: answer "where is the cursor?" as a terminal would, or
                // the console waits for it (Windows asks once when a program starts)
                let asked = o.1.is_none() && buf[..n].windows(4).any(|w| w == b"\x1b[6n");
                drop(o);
                if asked {
                    c2.type_in(b"\x1b[1;1R");
                }
            }
        });
        // the program's end
        let c3 = c.clone();
        let (home3, target3) = (self.home.clone(), h.target.clone());
        let host3 = self.clone();
        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
            // let the last output through first
            std::thread::sleep(Duration::from_millis(200));
            // it failed with no window showing it: the phones hear it from here
            if code != 0
                && !c3.ending.load(Ordering::SeqCst)
                && !c3.out.lock().map(|o| o.1.is_some()).unwrap_or(true)
            {
                push_from_host(&home3, &target3, &format!("stopped with an error ({code})"));
            }
            // nobody is looking: the report is kept from here (a window keeps its own)
            if code != 0
                && !c3.ending.load(Ordering::SeqCst)
                && !c3.out.lock().map(|o| o.1.is_some()).unwrap_or(true)
            {
                agentdeck_core::report::write(&home3, &target3, code, &c3.text(300));
            }
            if let Ok(mut e) = c3.exit.lock() {
                *e = Some(code);
            }
            // what it showed last, kept: an agent reading it after its tab closed still sees
            // why it ended
            // (not when a new run of the pane replaced it: that one's screen is what counts)
            let replaced = host3
                .consoles
                .lock()
                .ok()
                .and_then(|m| m.get(&target3).cloned())
                .is_some_and(|now| !Arc::ptr_eq(&now, &c3));
            if !replaced {
                agentdeck_core::console::save_ended(&home3, &target3, code, &c3.text(300));
            }
            if let Ok(mut o) = c3.out.lock() {
                if let Some((_, s)) = &mut o.1 {
                    let _ = write_frame(s, EXIT, &code.to_le_bytes());
                }
            }
            // the pseudo console stays open while the console is kept (its last screen stays
            // readable, and what the program left running in the background keeps running); it
            // closes when the console is freed: its tab closed, or a new run replaced it
        });
        Ok(c)
    }

    fn attach(self: &Arc<Self>, target: &str, c: Arc<Console>, mut conn: TcpStream) -> Result<()> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut o = c.out.lock().map_err(|_| anyhow::anyhow!("lock"))?;
            // a window that stops reading mustn't hold the console's output (and everything
            // waiting on it) forever: its writes give up after a while, and it counts as gone
            conn.set_write_timeout(Some(Duration::from_secs(5))).ok();
            let mut w = conn.try_clone()?;
            write_frame(&mut w, OUTPUT, &o.0)?;
            write_frame(&mut w, REPLAYED, &[])?;
            if let Some(code) = c.exit.lock().ok().and_then(|e| *e) {
                write_frame(&mut w, EXIT, &code.to_le_bytes())?;
            }
            // a window connecting again takes over from the one before
            if let Some((_, old)) = o.1.replace((id, w)) {
                let _ = old.shutdown(Shutdown::Both);
            }
        }
        while let Ok((kind, data)) = read_frame(&mut conn) {
            match kind {
                INPUT => c.type_in(&data),
                RESIZE if data.len() == 4 => {
                    let cols = u16::from_le_bytes([data[0], data[1]]);
                    let rows = u16::from_le_bytes([data[2], data[3]]);
                    if let Ok(mut s) = c.size.lock() {
                        *s = (cols.max(10), rows.max(3));
                    }
                    // Windows redraws the console after a resize (also a window connecting
                    // and sending its size): output right after isn't the program's
                    if let Ok(mut r) = c.resized.lock() {
                        *r = Some(Instant::now());
                    }
                    if let Some(m) = c.master.lock().ok().as_ref().and_then(|m| m.as_ref()) {
                        let _ = m.resize(PtySize {
                            rows: rows.max(3),
                            cols: cols.max(10),
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                }
                CLOSE => {
                    c.end();
                    if let Ok(mut m) = self.consoles.lock() {
                        if m.get(target).is_some_and(|x| Arc::ptr_eq(x, &c)) {
                            m.remove(target);
                        }
                    }
                    break;
                }
                _ => {}
            }
        }
        if let Ok(mut o) = c.out.lock() {
            if o.1.as_ref().is_some_and(|(i, _)| *i == id) {
                o.1 = None;
            }
        }
        if let Ok(mut t) = self.last_window.lock() {
            *t = Instant::now();
        }
        Ok(())
    }
}

/// A notification from the host (no window was showing the console): to the phones, named
/// like the window names it ("Space › pane").
/// In a thread of its own: it goes over the network, and the console mustn't wait for it.
fn push_from_host(home: &Path, target: &str, what: &str) {
    let (home, target, what) = (home.to_path_buf(), target.to_string(), what.to_string());
    std::thread::spawn(move || {
        let name = agentdeck_core::phone::names(&home)
            .remove(&target)
            .unwrap_or_else(|| target.clone());
        let msg = agentdeck_core::push::Message {
            title: &what,
            body: &name,
            target: &target,
        };
        if agentdeck_core::push::send(&home, &msg, None) > 0 {
            agentdeck_core::log::write(
                &home,
                "host",
                &format!("pushed to the phones: {name}: {what}"),
            );
        }
    });
}

/// A PNG as RGBA pixels: (width, height, bytes). Big pictures are refused (the phone page
/// makes them smaller first).
fn png_rgba(data: &[u8]) -> std::result::Result<(usize, usize, Vec<u8>), String> {
    let bad = |e: png::DecodingError| format!("not a picture AgentDeck can read: {e}");
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().map_err(bad)?;
    let (w, h) = (r.info().width as usize, r.info().height as usize);
    if w == 0 || h == 0 || w > 8000 || h > 8000 {
        return Err("the picture is too big (at most 8000 pixels a side)".into());
    }
    let mut buf = vec![0u8; r.output_buffer_size().ok_or("the picture is too big")?];
    let f = r.next_frame(&mut buf).map_err(bad)?;
    buf.truncate(f.buffer_size());
    let rgba = match f.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return Err("an indexed PNG was not expanded".into()),
    };
    if rgba.len() != w * h * 4 {
        return Err("the picture's size doesn't match its pixels".into());
    }
    Ok((w, h, rgba))
}

/// The last bracketed-paste switch in `b`, if any.
fn bracketed_paste(b: &[u8]) -> Option<bool> {
    let on = b.windows(8).rposition(|w| w == b"\x1b[?2004h");
    let off = b.windows(8).rposition(|w| w == b"\x1b[?2004l");
    match (on, off) {
        (Some(a), Some(z)) => Some(a > z),
        (Some(_), None) => Some(true),
        (None, Some(_)) => Some(false),
        (None, None) => None,
    }
}

// ================================================================ window side

/// The running host, started if needed.
pub fn ensure(home: &Path) -> Result<Info> {
    agentdeck_core::console::ensure(home, &agentdeck_core::util::current_exe()?)
}

/// A connection to one console in the host. Dropping it leaves the console running.
pub struct Conn {
    stream: Mutex<TcpStream>,
}

impl Conn {
    /// Start `program args` in the host (replacing a console of the same target), or with
    /// `program` empty, connect to the one it has.
    pub fn open(
        home: &Path,
        target: &str,
        program: Option<(&Path, &[String], &Path)>,
        cols: u16,
        rows: u16,
    ) -> Result<(Conn, TcpStream)> {
        let info = ensure(home)?;
        let hello = match program {
            Some((p, args, cwd)) => Hello {
                op: "spawn".into(),
                target: target.into(),
                program: p.display().to_string(),
                args: args.to_vec(),
                cwd: cwd.display().to_string(),
                cols,
                rows,
                ..Default::default()
            },
            None => Hello {
                op: "attach".into(),
                target: target.into(),
                ..Default::default()
            },
        };
        let s = agentdeck_core::console::connect(&info, hello)?;
        let reader = s.try_clone()?;
        Ok((
            Conn {
                stream: Mutex::new(s),
            },
            reader,
        ))
    }

    fn send(&self, kind: u8, data: &[u8]) {
        if let Ok(mut s) = self.stream.lock() {
            let _ = write_frame(&mut *s, kind, data);
        }
    }
    pub fn input(&self, b: &[u8]) {
        self.send(INPUT, b);
    }
    pub fn resize(&self, cols: u16, rows: u16) {
        let mut d = cols.to_le_bytes().to_vec();
        d.extend(rows.to_le_bytes());
        self.send(RESIZE, &d);
    }
    /// End the program and forget the console (the tab was closed).
    pub fn close(&self) {
        self.send(CLOSE, &[]);
    }
    /// Stop listening (the console keeps running in the host).
    pub fn detach(&self) {
        if let Ok(s) = self.stream.lock() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_mode() {
        assert_eq!(bracketed_paste(b"x\x1b[?2004hy"), Some(true));
        assert_eq!(bracketed_paste(b"\x1b[?2004h..\x1b[?2004l"), Some(false));
        assert_eq!(bracketed_paste(b"plain"), None);
    }

    #[test]
    fn a_png_becomes_pixels() {
        // a 2x1 picture: red, then half-transparent blue
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 2, 1);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 255, 0, 0, 255, 128])
                .unwrap();
        }
        let (w, h, px) = png_rgba(&png).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(px, vec![255, 0, 0, 255, 0, 0, 255, 128]);
        assert!(png_rgba(b"not a png").is_err());
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 64);
    }
}
