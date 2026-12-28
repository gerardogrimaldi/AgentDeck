//! Bringing the phone page back when it doesn't answer. The page lives in the console host; a
//! host from before `phone-restart` (still running after an update: it keeps the consoles) can't
//! restart it, so the window serves the page itself then, reaching the consoles through the
//! host's ordinary commands (list, read, type, start).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use agentdeck_core::console;
use agentdeck_core::console::Listed;
use agentdeck_core::phone::Consoles;

/// The window serves the page (set once: the window's run then follows the settings).
static IN_WINDOW: AtomicBool = AtomicBool::new(false);

struct ViaHost(PathBuf);

impl Consoles for ViaHost {
    fn list(&self) -> Vec<Listed> {
        console::list(&self.0)
    }
    fn text(&self, target: &str, lines: u32) -> Option<String> {
        console::read(&self.0, target, lines).ok()
    }
    fn input(&self, target: &str, data: &[u8], paste: bool) -> Result<(), String> {
        let text = String::from_utf8_lossy(data);
        let r = if paste {
            console::send(&self.0, target, &text, false)
        } else {
            console::input(&self.0, target, &text)
        };
        r.map_err(|e| format!("{e:#}"))
    }
    fn restart(&self, target: &str) -> Result<(), String> {
        let home = agentdeck_core::Home::found_at(&self.0);
        let cfg = home.load().map_err(|e| format!("{e:#}"))?;
        let cli = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(agentdeck_core::util::CLI_EXE);
        let _ = console::close(&self.0, target);
        console::start_pane(&home, &cfg, target, &cli).map_err(|e| format!("{e:#}"))
    }
}

/// Start the phone page again: the host restarts its own, or (an older host, or none) the
/// window serves it. Off the window's thread: it talks to the host.
pub fn revive(home: &Path) {
    let home = home.to_path_buf();
    std::thread::spawn(move || match console::phone_restart(&home) {
        Ok(()) => {}
        Err(_) if IN_WINDOW.swap(true, Ordering::SeqCst) => {
            // the window's own run already: start it again
            agentdeck_core::phone::run(home.clone(), Arc::new(ViaHost(home.clone())));
        }
        Err(e) => {
            agentdeck_core::log::write(
                &home,
                "phone",
                &format!("the console host can't restart the page ({e:#}): the window serves it"),
            );
            agentdeck_core::phone::run(home.clone(), Arc::new(ViaHost(home.clone())));
        }
    });
}

/// Whether the page answers at any of `addrs` (a quick connect to this PC).
pub fn answers(addrs: &[std::net::SocketAddr]) -> bool {
    addrs.iter().any(|a| {
        std::net::TcpStream::connect_timeout(a, std::time::Duration::from_millis(300)).is_ok()
    })
}
