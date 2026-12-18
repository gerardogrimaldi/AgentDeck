//! Consoles that outlive the window. A small background process (`agentdeck-app --host`)
//! owns the console programs; the window connects to it over a localhost socket (guarded by a
//! random token kept in the config folder), replays what each console printed and then
//! streams it live. When the window restarts for an update the consoles keep running and the
//! new window picks them up again. A normal close of AgentDeck still ends them.

use anyhow::{bail, Context, Result};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bumped when the frames change; a window only talks to a host of the same protocol.
pub const PROTOCOL: u32 = 1;
/// Output kept per console for a window that (re)connects.
const KEEP: usize = 2 * 1024 * 1024;
/// With no window connected for this long, the host ends its consoles and quits.
const ORPHAN: Duration = Duration::from_secs(10 * 60);

// frame kinds: window → host
pub const HELLO: u8 = 1;
pub const INPUT: u8 = 2;
pub const RESIZE: u8 = 3;
pub const CLOSE: u8 = 4;
// host → window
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
    let mut h = [0u8; 5];
    r.read_exact(&mut h)?;
    let len = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
    if len > 64 * 1024 * 1024 {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut data = vec![0u8; len];
    r.read_exact(&mut data)?;
    Ok((h[0], data))
}

#[derive(Serialize, Deserialize, Clone)]
struct Info {
    port: u16,
    token: String,
    pid: u32,
    protocol: u32,
}

fn info_path(home: &Path) -> PathBuf {
    home.join("state").join("host.json")
}

/// What the window asks for in its first frame.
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
}

/// A console the host keeps.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Listed {
    pub target: String,
    pub exit: Option<i32>,
}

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
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    /// Recent output, and the window connected to it (id, stream) — one lock for both, so
    /// a window that connects gets the replay and then every byte after it, in order.
    out: Mutex<Out>,
    exit: Mutex<Option<i32>>,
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
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(&info)?)?;
    std::fs::rename(&tmp, &p)?;
    agentdeck_core::log::write(home, "host", &format!("started (pid {})", info.pid));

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
        if attached {
            if let Ok(mut t) = h2.last_window.lock() {
                *t = Instant::now();
            }
        } else if h2
            .last_window
            .lock()
            .map(|t| t.elapsed() > ORPHAN)
            .unwrap_or(false)
        {
            h2.shutdown("no window for 10 minutes");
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

impl Host {
    fn shutdown(&self, why: &str) -> ! {
        if let Ok(c) = self.consoles.lock() {
            for x in c.values() {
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
        let (kind, data) = read_frame(&mut conn)?;
        if kind != HELLO {
            bail!("expected hello");
        }
        let hello: Hello = serde_json::from_slice(&data)?;
        if hello.token != self.token {
            bail!("wrong token");
        }
        match hello.op.as_str() {
            "ping" => write_frame(&mut conn, REPLY, &serde_json::to_vec(&PROTOCOL)?)?,
            "list" => {
                let list: Vec<Listed> = self
                    .consoles
                    .lock()
                    .map(|c| {
                        c.iter()
                            .map(|(t, x)| Listed {
                                target: t.clone(),
                                exit: x.exit.lock().ok().and_then(|e| *e),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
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
            "attach" => {
                let c = self
                    .consoles
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&hello.target).cloned());
                match c {
                    Some(c) => self.attach(&hello.target, c, conn)?,
                    None => write_frame(&mut conn, REPLY, b"\"no such console\"")?,
                }
            }
            _ => bail!("unknown op"),
        }
        Ok(())
    }

    fn spawn(self: &Arc<Self>, h: &Hello) -> Result<Arc<Console>> {
        // a new run of the same pane replaces the old console
        if let Some(old) = self
            .consoles
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&h.target))
        {
            if let Ok(mut k) = old.killer.lock() {
                let _ = k.kill();
            }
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
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            out: Mutex::new((Vec::new(), None)),
            exit: Mutex::new(None),
        });
        if let Ok(mut m) = self.consoles.lock() {
            m.insert(h.target.clone(), c.clone());
        }
        // output: keep the tail, pass it on to the window
        let c2 = c.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let Ok(mut o) = c2.out.lock() else { break };
                o.0.extend_from_slice(&buf[..n]);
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
            }
        });
        // the program's end
        let c3 = c.clone();
        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
            // let the last output through first
            std::thread::sleep(Duration::from_millis(200));
            if let Ok(mut e) = c3.exit.lock() {
                *e = Some(code);
            }
            if let Ok(mut o) = c3.out.lock() {
                if let Some((_, s)) = &mut o.1 {
                    let _ = write_frame(s, EXIT, &code.to_le_bytes());
                }
            }
        });
        Ok(c)
    }

    fn attach(self: &Arc<Self>, target: &str, c: Arc<Console>, mut conn: TcpStream) -> Result<()> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut o = c.out.lock().map_err(|_| anyhow::anyhow!("lock"))?;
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
                INPUT => {
                    if let Ok(mut w) = c.writer.lock() {
                        let _ = w.write_all(&data);
                        let _ = w.flush();
                    }
                }
                RESIZE if data.len() == 4 => {
                    let cols = u16::from_le_bytes([data[0], data[1]]);
                    let rows = u16::from_le_bytes([data[2], data[3]]);
                    if let Ok(m) = c.master.lock() {
                        let _ = m.resize(PtySize {
                            rows: rows.max(3),
                            cols: cols.max(10),
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                }
                CLOSE => {
                    if let Ok(mut k) = c.killer.lock() {
                        let _ = k.kill();
                    }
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

// ================================================================ window side

fn read_info(home: &Path) -> Option<Info> {
    std::fs::read_to_string(info_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|i: &Info| i.protocol == PROTOCOL)
}

fn connect(info: &Info, hello: Hello) -> Result<TcpStream> {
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

fn request(info: &Info, op: &str) -> Result<Vec<u8>> {
    let mut s = connect(
        info,
        Hello {
            op: op.into(),
            ..Default::default()
        },
    )?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let (kind, data) = read_frame(&mut s)?;
    if kind != REPLY {
        bail!("unexpected answer from the host");
    }
    Ok(data)
}

/// The running host, if there is one (never starts it).
fn running(home: &Path) -> Option<Info> {
    let info = read_info(home)?;
    request(&info, "ping").ok().map(|_| info)
}

/// The running host, started if needed.
pub fn ensure(home: &Path) -> Result<()> {
    if running(home).is_some() {
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let mut c = std::process::Command::new(exe);
    c.arg("--host");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // its own process group, no console window
        c.creation_flags(0x0000_0200 | 0x0800_0000);
    }
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = c.spawn().context("starting the console host")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(i) = read_info(home) {
            if i.pid == child.id() && request(&i, "ping").is_ok() {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("the console host did not start")
}

/// Consoles the host is keeping (empty when no host runs).
pub fn list(home: &Path) -> Vec<Listed> {
    running(home)
        .and_then(|i| request(&i, "list").ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

/// End every console and the host.
pub fn shutdown(home: &Path) {
    if let Some(i) = read_info(home) {
        let _ = request(&i, "shutdown");
    }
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
        ensure(home)?;
        let info = read_info(home).context("console host info missing")?;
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
        let s = connect(&info, hello)?;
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
    fn tokens_differ() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 64);
    }
}
