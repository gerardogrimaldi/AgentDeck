//! One AgentDeck window per config folder. A second launch brings the open window to the
//! front, hands it any request (--start / --edit) and exits.

/// Holds the named mutex (Windows) or the locked file (elsewhere) for the life of the process.
pub struct Guard {
    #[cfg(windows)]
    _handle: isize,
    #[cfg(not(windows))]
    _file: std::fs::File,
}

#[cfg(windows)]
mod win {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateMutexW(
            attrs: *const std::ffi::c_void,
            initial_owner: i32,
            name: *const u16,
        ) -> isize;
        pub fn GetLastError() -> u32;
        pub fn CloseHandle(h: isize) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        pub fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        pub fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        pub fn SetForegroundWindow(hwnd: isize) -> i32;
        pub fn IsIconic(hwnd: isize) -> i32;
    }
    pub const ERROR_ALREADY_EXISTS: u32 = 183;
    pub const SW_RESTORE: i32 = 9;
    pub const SW_SHOW: i32 = 5;

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

/// Name of the lock for this config folder (so a test copy with another AGENTDECK_HOME can run).
#[cfg(windows)]
fn lock_name(home: &std::path::Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    home.display().to_string().to_lowercase().hash(&mut h);
    format!("Local\\AgentDeck-{:016x}", h.finish())
}

/// Try to become the only instance. `wait` keeps trying for a while (used right after an
/// update restart, while the old window is still closing).
#[cfg(windows)]
pub fn acquire(home: &std::path::Path, wait: std::time::Duration) -> Option<Guard> {
    let name = win::wide(&lock_name(home));
    let until = std::time::Instant::now() + wait;
    loop {
        // SAFETY: valid NUL-terminated name; the handle is kept open in the Guard.
        let h = unsafe { win::CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let existed = unsafe { win::GetLastError() } == win::ERROR_ALREADY_EXISTS;
        if h != 0 && !existed {
            return Some(Guard { _handle: h });
        }
        if h != 0 {
            unsafe { win::CloseHandle(h) };
        }
        if std::time::Instant::now() >= until {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Elsewhere: an exclusive lock on state/window.lock in the config folder, held while the window
/// lives (the system lets go of it when the process ends, even if it crashes).
#[cfg(not(windows))]
pub fn acquire(home: &std::path::Path, wait: std::time::Duration) -> Option<Guard> {
    let dir = home.join("state");
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("window.lock"))
        .ok()?;
    let until = std::time::Instant::now() + wait;
    loop {
        match file.try_lock() {
            Ok(()) => return Some(Guard { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            // held by another window, or the system can't lock files here: run anyway rather
            // than refuse to start when locks aren't supported
            Err(std::fs::TryLockError::WouldBlock) => return None,
            Err(std::fs::TryLockError::Error(_)) => return Some(Guard { _file: file }),
        }
    }
}

/// Bring the already-open AgentDeck window to the front.
pub fn focus_existing() {
    #[cfg(windows)]
    {
        let title = win::wide("AgentDeck");
        // SAFETY: plain Win32 calls with a valid NUL-terminated title.
        unsafe {
            let hwnd = win::FindWindowW(std::ptr::null(), title.as_ptr());
            if hwnd != 0 {
                win::ShowWindow(
                    hwnd,
                    if win::IsIconic(hwnd) != 0 {
                        win::SW_RESTORE
                    } else {
                        win::SW_SHOW
                    },
                );
                win::SetForegroundWindow(hwnd);
            }
        }
    }
}
