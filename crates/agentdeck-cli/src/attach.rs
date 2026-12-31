//! `agentdeck console attach <target>`: take over a console of the AgentDeck host in this terminal.
//!
//! The host keeps every console and lets one viewer at a time look at it. Attaching makes this
//! terminal the viewer (the window lets go, and takes the console back by itself when this
//! terminal detaches): what the console prints comes here, and what is typed here goes into it.
//! Ctrl+\ lets go. The console keeps running either way.

use agentdeck_core::console::{
    connect, read_frame, running, write_frame, Hello, EXIT, INPUT, OUTPUT, REPLAYED, REPLY, RESIZE,
};
use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The key that lets go: Ctrl+\ (0x1C).
const DETACH: u8 = 0x1c;

/// How an attach ended.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Ended {
    /// The person pressed Ctrl+\.
    Detached,
    /// The console's program ended with this code.
    Exited(i32),
    /// The connection closed: another terminal or the window took the console over, or the host went away.
    Closed,
}

/// Keeps a UTF-8 text that arrives in pieces whole: a character cut in two waits for its other half.
#[derive(Default)]
pub struct Utf8Tail(Vec<u8>);

impl Utf8Tail {
    /// The text that is complete so far (bytes that are not text become U+FFFD).
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.0.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.0) {
                Ok(s) => {
                    out.push_str(s);
                    self.0.clear();
                    return out;
                }
                Err(e) => {
                    let (ok, rest) = self.0.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(ok).unwrap_or(""));
                    match e.error_len() {
                        // a character that is not finished: keep it for the next piece
                        None => {
                            self.0 = rest.to_vec();
                            return out;
                        }
                        // bytes that are not text at all
                        Some(n) => {
                            out.push('\u{FFFD}');
                            self.0 = rest[n..].to_vec();
                        }
                    }
                }
            }
        }
    }
}

fn size_frame(cols: u16, rows: u16) -> Vec<u8> {
    let mut d = cols.to_le_bytes().to_vec();
    d.extend(rows.to_le_bytes());
    d
}

/// Move bytes both ways until the attach ends. `size` says how big the terminal is (columns, rows).
pub fn pump(
    stream: TcpStream,
    input: Box<dyn Read + Send>,
    output: Box<dyn Write + Send>,
    size: Box<dyn Fn() -> (u16, u16) + Send>,
) -> Result<Ended> {
    let mut rd = stream.try_clone()?;
    let wr = Arc::new(Mutex::new(stream));
    // the first frames are what the console printed before: not replayed, the screen is redrawn
    // below (a raw replay would run every old escape code again)
    loop {
        let (kind, data) = read_frame(&mut rd).context("the console host closed the connection")?;
        match kind {
            REPLY => {
                let msg: std::result::Result<serde_json::Value, _> = serde_json::from_slice(&data);
                let text = match msg {
                    Ok(serde_json::Value::String(s)) => s,
                    Ok(v) => v.to_string(),
                    Err(_) => String::from_utf8_lossy(&data).into_owned(),
                };
                bail!("console host: {text}");
            }
            REPLAYED => break,
            EXIT if data.len() == 4 => {
                return Ok(Ended::Exited(i32::from_le_bytes([
                    data[0], data[1], data[2], data[3],
                ])));
            }
            _ => {}
        }
    }
    // Windows redraws a console when it is resized: one column less, then the real size (never
    // a row more: that redraw is taller than the terminal and scrolls it, a line off from then on)
    let (cols, rows) = size();
    {
        let mut w = wr.lock().map_err(|_| anyhow::anyhow!("lock"))?;
        write_frame(&mut *w, RESIZE, &size_frame(cols.saturating_sub(1), rows))?;
        write_frame(&mut *w, RESIZE, &size_frame(cols, rows))?;
    }

    let done: Arc<(Mutex<Option<Ended>>, Condvar)> = Arc::new((Mutex::new(None), Condvar::new()));
    let finish = {
        let done = done.clone();
        move |e: Ended| {
            let (m, c) = &*done;
            if let Ok(mut g) = m.lock() {
                g.get_or_insert(e);
            }
            c.notify_all();
        }
    };

    // what the console prints
    {
        let finish = finish.clone();
        let mut output = output;
        std::thread::spawn(move || {
            let mut tail = Utf8Tail::default();
            loop {
                match read_frame(&mut rd) {
                    Ok((OUTPUT, data)) => {
                        let text = tail.push(&data);
                        if output
                            .write_all(text.as_bytes())
                            .and_then(|_| output.flush())
                            .is_err()
                        {
                            return finish(Ended::Detached);
                        }
                    }
                    Ok((EXIT, d)) if d.len() == 4 => {
                        return finish(Ended::Exited(i32::from_le_bytes([d[0], d[1], d[2], d[3]])));
                    }
                    Ok(_) => {}
                    Err(_) => return finish(Ended::Closed),
                }
            }
        });
    }
    // what is typed
    {
        let finish = finish.clone();
        let wr = wr.clone();
        let mut input = input;
        std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            loop {
                let n = match input.read(&mut buf) {
                    Ok(0) | Err(_) => return finish(Ended::Detached),
                    Ok(n) => n,
                };
                let chunk = &buf[..n];
                let (send, detach) = match chunk.iter().position(|b| *b == DETACH) {
                    Some(i) => (&chunk[..i], true),
                    None => (chunk, false),
                };
                if !send.is_empty() {
                    let ok = wr
                        .lock()
                        .map(|mut w| write_frame(&mut *w, INPUT, send).is_ok())
                        .unwrap_or(false);
                    if !ok {
                        return finish(Ended::Closed);
                    }
                }
                if detach {
                    return finish(Ended::Detached);
                }
            }
        });
    }
    // the terminal's size, kept up to date
    {
        let wr = wr.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            let mut last = (cols, rows);
            loop {
                std::thread::sleep(Duration::from_millis(250));
                if done.0.lock().map(|g| g.is_some()).unwrap_or(true) {
                    return;
                }
                let now = size();
                if now != last {
                    last = now;
                    let ok = wr
                        .lock()
                        .map(|mut w| {
                            write_frame(&mut *w, RESIZE, &size_frame(now.0, now.1)).is_ok()
                        })
                        .unwrap_or(false);
                    if !ok {
                        return;
                    }
                }
            }
        });
    }
    let (m, c) = &*done;
    let mut g = m.lock().map_err(|_| anyhow::anyhow!("lock"))?;
    while g.is_none() {
        g = c.wait(g).map_err(|_| anyhow::anyhow!("lock"))?;
    }
    // let go of the console (the host then lets another viewer, the window, have it)
    if let Ok(w) = wr.lock() {
        let _ = w.shutdown(std::net::Shutdown::Both);
    }
    Ok(g.take().unwrap_or(Ended::Closed))
}

/// Attach this terminal to `target`. Returns the exit code of the command.
pub fn run(home: &Path, target: &str) -> Result<i32> {
    let info =
        running(home).context("AgentDeck's consoles are not running (open AgentDeck first)")?;
    let guard = term::Raw::enter().context(if cfg!(windows) {
        "attach needs a terminal (run it in Windows Terminal, PowerShell or cmd)"
    } else {
        "attach needs a terminal"
    })?;
    let stream = connect(
        &info,
        Hello {
            op: "attach".into(),
            target: target.into(),
            ..Default::default()
        },
    )?;
    let ended = pump(
        stream,
        Box::new(std::io::stdin()),
        Box::new(std::io::stdout()),
        Box::new(term::size),
    );
    drop(guard);
    // the screen as it was, and what happened
    let ended = ended?;
    let (msg, code) = match ended {
        Ended::Detached => (format!("[detached from {target}; it keeps running]"), 0),
        Ended::Exited(c) => (format!("[{target} ended with exit code {c}]"), 0),
        Ended::Closed => (
            format!(
                "[{target} was taken over by another terminal or the window, or AgentDeck closed]"
            ),
            0,
        ),
    };
    println!("{msg}");
    Ok(code)
}

/// A Unix terminal (Linux, macOS): raw input, the screen kept for afterwards.
#[cfg(unix)]
mod term {
    /// Raw input while it lives; the terminal as it was after.
    pub struct Raw {
        old: libc::termios,
    }

    impl Raw {
        pub fn enter() -> Option<Raw> {
            unsafe {
                let mut old = std::mem::zeroed::<libc::termios>();
                if libc::isatty(0) == 0 || libc::tcgetattr(0, &mut old) != 0 {
                    return None; // not a terminal
                }
                // keys arrive as they are typed (Ctrl+C included, for the program in the console)
                let mut raw = old;
                libc::cfmakeraw(&mut raw);
                libc::tcsetattr(0, libc::TCSANOW, &raw);
                // a screen of its own: the terminal comes back as it was
                print!("\x1b[?1049h\x1b[2J\x1b[H");
                let _ = std::io::Write::flush(&mut std::io::stdout());
                Some(Raw { old })
            }
        }
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            print!("\x1b[?1049l\x1b[0m\x1b[?25h");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, &self.old);
            }
        }
    }

    /// The terminal's size: columns, rows.
    pub fn size() -> (u16, u16) {
        unsafe {
            let mut w = std::mem::zeroed::<libc::winsize>();
            if libc::ioctl(1, libc::TIOCGWINSZ, &mut w) != 0 || w.ws_col == 0 {
                return (100, 30);
            }
            (w.ws_col.max(10), w.ws_row.max(3))
        }
    }
}

/// The Windows console: raw input, escape codes on, the screen kept for afterwards.
#[cfg(windows)]
mod term {
    use std::ffi::c_void;

    type Handle = *mut c_void;
    #[repr(C)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }
    #[repr(C)]
    struct ScreenInfo {
        size: Coord,
        cursor: Coord,
        attrs: u16,
        window: SmallRect,
        max: Coord,
    }
    extern "system" {
        fn GetStdHandle(n: u32) -> Handle;
        fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: Handle, mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(h: Handle, info: *mut ScreenInfo) -> i32;
        fn GetConsoleOutputCP() -> u32;
        fn SetConsoleOutputCP(cp: u32) -> i32;
    }
    const STD_INPUT: u32 = -10i32 as u32;
    const STD_OUTPUT: u32 = -11i32 as u32;
    const IN_PROCESSED: u32 = 0x1;
    const IN_LINE: u32 = 0x2;
    const IN_ECHO: u32 = 0x4;
    const IN_VT: u32 = 0x200;
    const OUT_PROCESSED: u32 = 0x1;
    const OUT_VT: u32 = 0x4;

    /// Raw input and VT output while it lives; the terminal as it was after.
    pub struct Raw {
        input: Handle,
        output: Handle,
        old_in: u32,
        old_out: u32,
        old_cp: u32,
    }

    impl Raw {
        pub fn enter() -> Option<Raw> {
            unsafe {
                let (input, output) = (GetStdHandle(STD_INPUT), GetStdHandle(STD_OUTPUT));
                let (mut old_in, mut old_out) = (0u32, 0u32);
                if GetConsoleMode(input, &mut old_in) == 0
                    || GetConsoleMode(output, &mut old_out) == 0
                {
                    return None; // not a terminal
                }
                let old_cp = GetConsoleOutputCP();
                // keys arrive as they are typed (Ctrl+C included, for the program in the console),
                // as the escape codes a terminal sends
                SetConsoleMode(
                    input,
                    (old_in & !(IN_PROCESSED | IN_LINE | IN_ECHO)) | IN_VT,
                );
                SetConsoleMode(output, old_out | OUT_PROCESSED | OUT_VT);
                SetConsoleOutputCP(65001);
                // a screen of its own: the terminal comes back as it was
                print!("\x1b[?1049h\x1b[2J\x1b[H");
                let _ = std::io::Write::flush(&mut std::io::stdout());
                Some(Raw {
                    input,
                    output,
                    old_in,
                    old_out,
                    old_cp,
                })
            }
        }
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            unsafe {
                print!("\x1b[?1049l\x1b[0m\x1b[?25h");
                let _ = std::io::Write::flush(&mut std::io::stdout());
                SetConsoleMode(self.input, self.old_in);
                SetConsoleMode(self.output, self.old_out);
                SetConsoleOutputCP(self.old_cp);
            }
        }
    }

    /// The terminal's size: columns, rows.
    pub fn size() -> (u16, u16) {
        unsafe {
            let mut i = std::mem::zeroed::<ScreenInfo>();
            if GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT), &mut i) == 0 {
                return (100, 30);
            }
            let w = (i.window.right - i.window.left + 1).max(10) as u16;
            let h = (i.window.bottom - i.window.top + 1).max(3) as u16;
            (w, h)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn text_cut_in_the_middle_of_a_character_waits_for_the_rest() {
        let mut t = Utf8Tail::default();
        let euro = "€".as_bytes(); // three bytes
        assert_eq!(t.push(b"a"), "a");
        assert_eq!(t.push(&euro[..2]), "");
        assert_eq!(t.push(&euro[2..]), "€");
        // bytes that are not text at all do not stop the rest
        assert_eq!(t.push(b"x\xffy"), "x\u{FFFD}y");
        // ...and a whole text passes through
        assert_eq!(t.push("ñandú ✓".as_bytes()), "ñandú ✓");
    }

    /// A stand-in host: sends what a console would, records what the terminal sent.
    #[allow(clippy::type_complexity)]
    fn fake_host(
        script: Vec<(u8, Vec<u8>)>,
    ) -> (
        std::net::SocketAddr,
        std::thread::JoinHandle<Vec<(u8, Vec<u8>)>>,
    ) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut rd = s.try_clone().unwrap();
            for (k, d) in &script {
                write_frame(&mut s, *k, d).unwrap();
            }
            // what the terminal sends, until it lets go
            let mut got = Vec::new();
            s.set_read_timeout(Some(Duration::from_secs(3))).ok();
            while let Ok((k, d)) = read_frame(&mut rd) {
                got.push((k, d));
            }
            got
        });
        (addr, h)
    }

    struct Shared(Arc<Mutex<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn what_the_console_prints_comes_out_and_what_is_typed_goes_in_until_ctrl_backslash() {
        let (addr, host) = fake_host(vec![
            (OUTPUT, b"old screen that is not replayed".to_vec()),
            (REPLAYED, vec![]),
            (OUTPUT, "hello \u{20ac}".as_bytes()[..8].to_vec()), // cut inside the euro sign
            (OUTPUT, "\u{20ac}".as_bytes()[2..].to_vec()),
        ]);
        let screen = Arc::new(Mutex::new(Vec::new()));
        let typed: Vec<u8> = b"ls\r\x1b[Aok\x1cnever sent".to_vec();
        // the person starts typing a moment after the console printed (the pump stops reading when it lets go)
        struct Later(std::io::Cursor<Vec<u8>>);
        impl Read for Later {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_millis(400));
                self.0.read(b)
            }
        }
        let ended = pump(
            TcpStream::connect(addr).unwrap(),
            Box::new(Later(std::io::Cursor::new(typed))),
            Box::new(Shared(screen.clone())),
            Box::new(|| (120, 40)),
        )
        .unwrap();
        assert_eq!(ended, Ended::Detached);
        let got = host.join().unwrap();
        // the size is sent (one column less, then the real one) to make the console redraw
        assert_eq!(got[0], (RESIZE, size_frame(119, 40)));
        assert_eq!(got[1], (RESIZE, size_frame(120, 40)));
        // what was typed before Ctrl+\\ arrived, in order, and nothing after it
        let typed_in: Vec<u8> = got
            .iter()
            .filter(|(k, _)| *k == INPUT)
            .flat_map(|(_, d)| d.clone())
            .collect();
        assert_eq!(typed_in, b"ls\r\x1b[Aok");
        // the old replay is not printed, the text is whole
        let out = String::from_utf8(screen.lock().unwrap().clone()).unwrap();
        assert_eq!(
            out, "hello \u{20ac}",
            "the old replay is not printed and the cut character is whole"
        );
    }

    #[test]
    fn when_the_console_ends_its_code_comes_back() {
        let (addr, host) = fake_host(vec![
            (REPLAYED, vec![]),
            (OUTPUT, b"bye\r\n".to_vec()),
            (EXIT, 3i32.to_le_bytes().to_vec()),
        ]);
        // a person who types nothing: input that never ends
        struct Never;
        impl Read for Never {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_secs(5));
                Ok(0)
            }
        }
        let screen = Arc::new(Mutex::new(Vec::new()));
        let ended = pump(
            TcpStream::connect(addr).unwrap(),
            Box::new(Never),
            Box::new(Shared(screen.clone())),
            Box::new(|| (80, 24)),
        )
        .unwrap();
        assert_eq!(ended, Ended::Exited(3));
        assert_eq!(
            String::from_utf8(screen.lock().unwrap().clone()).unwrap(),
            "bye\r\n"
        );
        let _ = host.join();
    }

    #[test]
    fn the_host_closing_or_refusing_is_reported() {
        // a console that is not there: the host answers with its reason
        let (addr, host) = fake_host(vec![(REPLY, br#""no console demo/x""#.to_vec())]);
        let err = pump(
            TcpStream::connect(addr).unwrap(),
            Box::new(std::io::empty()),
            Box::new(std::io::sink()),
            Box::new(|| (80, 24)),
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("no console demo/x"), "{err:#}");
        let _ = host.join();
        // taken over: the connection just closes
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            write_frame(&mut s, REPLAYED, &[]).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        struct Never;
        impl Read for Never {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                std::thread::sleep(Duration::from_secs(5));
                Ok(0)
            }
        }
        let ended = pump(
            TcpStream::connect(addr).unwrap(),
            Box::new(Never),
            Box::new(std::io::sink()),
            Box::new(|| (80, 24)),
        )
        .unwrap();
        assert_eq!(ended, Ended::Closed);
        let _ = h.join();
    }
}
