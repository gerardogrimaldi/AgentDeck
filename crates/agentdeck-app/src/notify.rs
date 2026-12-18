//! Getting the user's attention from outside the window: a flashing taskbar button and a
//! Windows notification (a tray balloon, which Windows 10/11 shows as a toast without the
//! app having to be registered).

/// Flash the taskbar button until the window comes to the front.
pub fn flash(hwnd: isize) {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct FlashWInfo {
            cb_size: u32,
            hwnd: isize,
            flags: u32,
            count: u32,
            timeout: u32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn FlashWindowEx(info: *const FlashWInfo) -> i32;
        }
        const FLASHW_TRAY: u32 = 2;
        const FLASHW_TIMERNOFG: u32 = 12;
        if hwnd == 0 {
            return;
        }
        let info = FlashWInfo {
            cb_size: std::mem::size_of::<FlashWInfo>() as u32,
            hwnd,
            flags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            count: 0,
            timeout: 0,
        };
        // SAFETY: plain struct with a valid window handle, read during the call only.
        unsafe {
            FlashWindowEx(&info);
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd;
}

#[cfg(windows)]
#[repr(C)]
struct NotifyIconData {
    cb_size: u32,
    hwnd: isize,
    id: u32,
    flags: u32,
    callback_message: u32,
    icon: isize,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    timeout_or_version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: [u8; 16],
    balloon_icon: isize,
}

#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *const NotifyIconData) -> i32;
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn LoadIconW(instance: isize, name: *const u16) -> isize;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

/// The tray icon that carries notifications; removed again when dropped.
#[derive(Default)]
pub struct Tray {
    hwnd: isize,
    added: bool,
}

#[cfg(windows)]
fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

impl Tray {
    /// Show a Windows notification. False when Windows refused it.
    pub fn toast(&mut self, hwnd: isize, title: &str, body: &str) -> bool {
        #[cfg(windows)]
        {
            const NIM_ADD: u32 = 0;
            const NIM_MODIFY: u32 = 1;
            const NIF_ICON: u32 = 2;
            const NIF_TIP: u32 = 4;
            const NIF_INFO: u32 = 0x10;
            const NIIF_USER: u32 = 4;
            const NIIF_LARGE_ICON: u32 = 0x20;
            if hwnd == 0 {
                return false;
            }
            // SAFETY: zeroed C struct filled field by field; handles come from Windows.
            unsafe {
                let mut d: NotifyIconData = std::mem::zeroed();
                d.cb_size = std::mem::size_of::<NotifyIconData>() as u32;
                d.hwnd = hwnd;
                d.id = 1;
                // the icon embedded in the exe (resource 1), else the generic one
                let mut icon = LoadIconW(
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::without_provenance::<u16>(1), // MAKEINTRESOURCE(1)
                );
                if icon == 0 {
                    icon = LoadIconW(0, std::ptr::without_provenance::<u16>(32512));
                }
                d.icon = icon;
                d.balloon_icon = icon;
                copy_wide(&mut d.tip, "AgentDeck");
                if !self.added || self.hwnd != hwnd {
                    d.flags = NIF_ICON | NIF_TIP;
                    self.added = Shell_NotifyIconW(NIM_ADD, &d) != 0 || self.added;
                    self.hwnd = hwnd;
                }
                d.flags = NIF_ICON | NIF_TIP | NIF_INFO;
                copy_wide(&mut d.info_title, title);
                copy_wide(&mut d.info, if body.is_empty() { " " } else { body });
                d.info_flags = NIIF_USER | NIIF_LARGE_ICON;
                Shell_NotifyIconW(NIM_MODIFY, &d) != 0
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (hwnd, title, body);
            false
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.added {
            const NIM_DELETE: u32 = 2;
            // SAFETY: same icon id and window as when it was added.
            unsafe {
                let mut d: NotifyIconData = std::mem::zeroed();
                d.cb_size = std::mem::size_of::<NotifyIconData>() as u32;
                d.hwnd = self.hwnd;
                d.id = 1;
                Shell_NotifyIconW(NIM_DELETE, &d);
            }
        }
    }
}
