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
        let cli = agentdeck_core::util::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(agentdeck_core::util::CLI_EXE);
        let _ = console::close(&self.0, target);
        console::start_pane(&home, &cfg, target, &cli).map_err(|e| format!("{e:#}"))
    }
}

/// The page is on and nothing answers at any of its addresses.
fn silent(home: &Path) -> bool {
    let Ok(cfg) = agentdeck_core::Home::found_at(home).load() else {
        return false;
    };
    let phone = cfg.settings.phone;
    let at: Vec<std::net::SocketAddr> = agentdeck_core::phone::addresses(&phone)
        .into_iter()
        .map(|ip| std::net::SocketAddr::new(ip, phone.port))
        .collect();
    phone.enabled && !at.is_empty() && !answers(&at)
}

fn serve_here(home: &Path, why: &str) {
    IN_WINDOW.store(true, Ordering::SeqCst);
    agentdeck_core::log::write(home, "phone", &format!("{why}: the window serves it"));
    agentdeck_core::phone::run(home.to_path_buf(), Arc::new(ViaHost(home.to_path_buf())));
}

/// Once the window is up: a page that is on and silent is started again. A host left from
/// before an update may no longer manage to serve it.
pub fn watch(home: &Path) {
    let home = home.to_path_buf();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(10));
        if silent(&home) {
            revive(&home);
        }
    });
}

/// Start the phone page again: the host restarts its own, or (an older host, or none, or one
/// whose page stays silent) the window serves it. Off the window's thread: it talks to the host.
pub fn revive(home: &Path) {
    let home = home.to_path_buf();
    std::thread::spawn(move || match console::phone_restart(&home) {
        // its word isn't enough: an old host says yes and serves nothing
        Ok(()) => {
            std::thread::sleep(std::time::Duration::from_secs(8));
            if silent(&home) {
                serve_here(&home, "the console host's page doesn't answer");
            }
        }
        Err(_) if IN_WINDOW.swap(true, Ordering::SeqCst) => {
            // the window's own run already: start it again
            agentdeck_core::phone::run(home.clone(), Arc::new(ViaHost(home.clone())));
        }
        Err(e) => serve_here(
            &home,
            &format!("the console host can't restart the page ({e:#})"),
        ),
    });
}

/// Whether the page answers at any of `addrs` (a quick connect to this PC).
pub fn answers(addrs: &[std::net::SocketAddr]) -> bool {
    addrs.iter().any(|a| {
        std::net::TcpStream::connect_timeout(a, std::time::Duration::from_millis(300)).is_ok()
    })
}
