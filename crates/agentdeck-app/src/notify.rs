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
#[repr(C)]
struct WndClassEx {
    cb_size: u32,
    style: u32,
    wnd_proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
    icon_sm: isize,
}

#[cfg(windows)]
#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: [i32; 2],
    private: u32,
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
    fn RegisterClassExW(c: *const WndClassEx) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *const std::ffi::c_void,
    ) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

/// The tray icon's messages come to our hidden window with this id.
#[cfg(windows)]
const CALLBACK: u32 = 0x8001; // WM_APP + 1

/// What a click on a notification should open, and who to tell.
struct Click {
    main: isize,
    target: Option<String>,
    clicked: Option<String>,
    ctx: Option<eframe::egui::Context>,
}

static CLICK: std::sync::Mutex<Click> = std::sync::Mutex::new(Click {
    main: 0,
    target: None,
    clicked: None,
    ctx: None,
});

/// The console whose notification was clicked since the last call (bring it up).
pub fn take_clicked() -> Option<String> {
    CLICK.lock().ok().and_then(|mut c| c.clicked.take())
}

#[cfg(windows)]
unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, w: usize, l: isize) -> isize {
    const NIN_BALLOONUSERCLICK: isize = 0x405;
    const WM_LBUTTONUP: isize = 0x202;
    if msg == CALLBACK && (l == NIN_BALLOONUSERCLICK || l == WM_LBUTTONUP) {
        let (main, ctx) = match CLICK.lock() {
            Ok(mut c) => {
                c.clicked = c.target.clone().or(Some(String::new()));
                (c.main, c.ctx.clone())
            }
            Err(_) => (0, None),
        };
        if main != 0 {
            // SAFETY: the main window's handle; plain calls.
            unsafe {
                if IsIconic(main) != 0 {
                    ShowWindow(main, 9); // SW_RESTORE
                }
                SetForegroundWindow(main);
            }
        }
        if let Some(c) = ctx {
            c.request_repaint();
        }
        return 0;
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A hidden window, on its own thread, that receives the tray icon's clicks.
#[cfg(windows)]
fn message_window() -> isize {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let class: Vec<u16> = "AgentDeckTray\0".encode_utf16().collect();
        // SAFETY: a class and window owned by this thread, which then runs their messages.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WndClassEx {
                cb_size: std::mem::size_of::<WndClassEx>() as u32,
                style: 0,
                wnd_proc,
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: 0,
                cursor: 0,
                background: 0,
                menu_name: std::ptr::null(),
                class_name: class.as_ptr(),
                icon_sm: 0,
            };
            RegisterClassExW(&wc);
            // HWND_MESSAGE (-3): a message-only window, never shown
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                -3,
                0,
                instance,
                std::ptr::null(),
            );
            let _ = tx.send(hwnd);
            if hwnd == 0 {
                return;
            }
            let mut m: Msg = std::mem::zeroed();
            while GetMessageW(&mut m, 0, 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    });
    rx.recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or(0)
}

/// The tray icon that carries notifications; removed again when dropped.
#[derive(Default)]
pub struct Tray {
    /// Our hidden window that owns the icon (0 until the first notification).
    owner: isize,
    added: bool,
}

#[cfg(windows)]
fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

impl Tray {
    /// Show a Windows notification for `target`; a click brings up the main window
    /// (`main`) on that console. False when Windows refused it.
    pub fn toast(
        &mut self,
        ctx: &eframe::egui::Context,
        main: isize,
        target: &str,
        title: &str,
        body: &str,
    ) -> bool {
        if let Ok(mut c) = CLICK.lock() {
            c.main = main;
            c.target = Some(target.to_string());
            c.ctx = Some(ctx.clone());
        }
        #[cfg(windows)]
        {
            const NIM_ADD: u32 = 0;
            const NIM_MODIFY: u32 = 1;
            const NIF_MESSAGE: u32 = 1;
            const NIF_ICON: u32 = 2;
            const NIF_TIP: u32 = 4;
            const NIF_INFO: u32 = 0x10;
            const NIIF_USER: u32 = 4;
            const NIIF_LARGE_ICON: u32 = 0x20;
            if self.owner == 0 {
                self.owner = message_window();
            }
            if self.owner == 0 {
                return false;
            }
            // SAFETY: zeroed C struct filled field by field; handles come from Windows.
            unsafe {
                let mut d: NotifyIconData = std::mem::zeroed();
                d.cb_size = std::mem::size_of::<NotifyIconData>() as u32;
                d.hwnd = self.owner;
                d.id = 1;
                d.callback_message = CALLBACK;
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
                if !self.added {
                    d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                    self.added = Shell_NotifyIconW(NIM_ADD, &d) != 0;
                }
                d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
                copy_wide(&mut d.info_title, title);
                copy_wide(&mut d.info, if body.is_empty() { " " } else { body });
                d.info_flags = NIIF_USER | NIIF_LARGE_ICON;
                Shell_NotifyIconW(NIM_MODIFY, &d) != 0
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (main, title, body);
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
                d.hwnd = self.owner;
                d.id = 1;
                Shell_NotifyIconW(NIM_DELETE, &d);
            }
        }
    }
}
