//! Web pages inside the window on Linux: WebKitGTK, placed as a child of AgentDeck's window.
//! That needs an X11 window (under Wayland the app runs through XWayland) and GTK's event
//! loop turned by hand, since the window's loop is winit's.

use std::sync::atomic::{AtomicBool, Ordering};

static READY: AtomicBool = AtomicBool::new(false);

/// Start GTK, before the window exists. False without an X server: then no web tabs.
pub fn init() -> bool {
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    // GTK must use X11 too: a page can only be a child of a window of the same kind
    std::env::set_var("GDK_BACKEND", "x11");
    let ok = gtk::init().is_ok();
    READY.store(ok, Ordering::Relaxed);
    ok
}

pub fn ready() -> bool {
    READY.load(Ordering::Relaxed)
}

/// Let GTK do what is waiting (the pages load, draw and take input here).
pub fn pump() {
    if !ready() {
        return;
    }
    // bounded: a busy page must not hold the frame
    for _ in 0..200 {
        if !gtk::events_pending() {
            break;
        }
        gtk::main_iteration_do(false);
    }
}
