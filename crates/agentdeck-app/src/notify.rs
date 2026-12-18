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
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(menu: isize, flags: u32, id: usize, text: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: isize,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: isize,
        rect: *const std::ffi::c_void,
    ) -> i32;
    fn DestroyMenu(menu: isize) -> i32;
    fn GetMessagePos() -> u32;
    fn PostMessageW(hwnd: isize, msg: u32, w: usize, l: isize) -> i32;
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
    /// "Quit AgentDeck" was picked in the tray menu.
    quit: bool,
    /// "Settings…" was picked in the tray menu.
    settings: bool,
    /// "Pause notifications" was switched in the tray menu (to be saved).
    paused_changed: bool,
}

/// Windows notifications and taskbar flashes are paused (badges in the window stay).
static PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn paused() -> bool {
    PAUSED.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_paused(p: bool) {
    PAUSED.store(p, std::sync::atomic::Ordering::Relaxed);
}

/// The console whose notification was clicked since the last call (bring it up).
pub fn take_clicked() -> Option<String> {
    CLICK.lock().ok().and_then(|mut c| c.clicked.take())
}

/// "Settings…" was picked in the tray menu since the last call.
pub fn take_settings() -> bool {
    CLICK
        .lock()
        .map(|mut c| std::mem::take(&mut c.settings))
        .unwrap_or(false)
}

/// "Pause notifications" was switched in the tray menu since the last call (save it).
pub fn take_paused_changed() -> bool {
    CLICK
        .lock()
        .map(|mut c| std::mem::take(&mut c.paused_changed))
        .unwrap_or(false)
}

static CLICK: std::sync::Mutex<Click> = std::sync::Mutex::new(Click {
    main: 0,
    target: None,
    clicked: None,
    ctx: None,
    quit: false,
    settings: false,
    paused_changed: false,
});

/// "Quit AgentDeck" was picked in the tray menu since the last call.
pub fn take_quit() -> bool {
    CLICK
        .lock()
        .map(|mut c| std::mem::take(&mut c.quit))
        .unwrap_or(false)
}

/// Bring the main window to the front (restored if minimized), and wake the app up.
#[cfg(windows)]
fn bring_up() {
    let (main, ctx) = CLICK
        .lock()
        .map(|c| (c.main, c.ctx.clone()))
        .unwrap_or((0, None));
    if main != 0 {
        // SAFETY: the main window's handle; plain calls.
        unsafe {
            if IsWindowVisible(main) == 0 {
                ShowWindow(main, 5); // SW_SHOW (it was hidden to the tray)
            }
            if IsIconic(main) != 0 {
                ShowWindow(main, 9); // SW_RESTORE
            }
            SetForegroundWindow(main);
        }
    }
    if let Some(c) = ctx {
        c.request_repaint();
    }
}

/// Right-click on the tray icon: Open or Hide, Settings, Pause notifications, Quit.
#[cfg(windows)]
fn tray_menu(owner: isize) {
    const MF_STRING: u32 = 0;
    const MF_SEPARATOR: u32 = 0x800;
    const TPM_RETURNCMD: u32 = 0x100;
    const TPM_RIGHTBUTTON: u32 = 2;
    const TPM_BOTTOMALIGN: u32 = 0x20;
    let main = CLICK.lock().map(|c| c.main).unwrap_or(0);
    // SAFETY: plain query on our own window.
    let shown = main != 0 && unsafe { IsWindowVisible(main) != 0 && IsIconic(main) == 0 };
    let w = |t: &str| -> Vec<u16> { t.encode_utf16().chain(std::iter::once(0)).collect() };
    let first = w(if shown {
        "Hide AgentDeck"
    } else {
        "Open AgentDeck"
    });
    let settings = w("Settings…");
    let pause = w(if paused() {
        "Resume notifications"
    } else {
        "Pause notifications"
    });
    let quit = w("Quit AgentDeck");
    // SAFETY: a menu made, shown and destroyed here; our own window owns it.
    let picked = unsafe {
        let m = CreatePopupMenu();
        if m == 0 {
            return;
        }
        AppendMenuW(m, MF_STRING, 1, first.as_ptr());
        AppendMenuW(m, MF_STRING, 3, settings.as_ptr());
        AppendMenuW(m, MF_STRING, 4, pause.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING, 2, quit.as_ptr());
        // where the mouse was for the click that opened this menu
        let pos = GetMessagePos();
        let pt = [
            (pos & 0xFFFF) as u16 as i16 as i32,
            (pos >> 16) as u16 as i16 as i32,
        ];
        // the menu closes on a click elsewhere only if its window is in front
        SetForegroundWindow(owner);
        let r = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt[0],
            pt[1],
            0,
            owner,
            std::ptr::null(),
        );
        PostMessageW(owner, 0, 0, 0); // WM_NULL, as Windows asks after a tray menu
        DestroyMenu(m);
        r
    };
    let wake = || {
        if let Some(c) = CLICK.lock().ok().and_then(|c| c.ctx.clone()) {
            c.request_repaint();
        }
    };
    match picked {
        1 if shown => {
            // hide to the tray: AgentDeck keeps running, the icon brings it back
            // SAFETY: our own window.
            unsafe {
                ShowWindow(main, 0); // SW_HIDE
            }
        }
        1 => bring_up(),
        3 => {
            if let Ok(mut c) = CLICK.lock() {
                c.settings = true;
            }
            bring_up();
        }
        4 => {
            set_paused(!paused());
            if let Ok(mut c) = CLICK.lock() {
                c.paused_changed = true;
            }
            wake();
        }
        2 => {
            if let Ok(mut c) = CLICK.lock() {
                c.quit = true;
            }
            // the close may ask about running panes: show the window for that
            bring_up();
        }
        _ => {}
    }
}

#[cfg(windows)]
unsafe extern "system" fn wnd_proc(hwnd: isize, msg: u32, w: usize, l: isize) -> isize {
    const NIN_BALLOONUSERCLICK: isize = 0x405;
    const WM_LBUTTONUP: isize = 0x202;
    const WM_RBUTTONUP: isize = 0x205;
    if msg == CALLBACK {
        match l {
            // the notification: go to the console that sent it
            NIN_BALLOONUSERCLICK => {
                if let Ok(mut c) = CLICK.lock() {
                    c.clicked = c.target.clone();
                }
                bring_up();
            }
            WM_LBUTTONUP => bring_up(),
            WM_RBUTTONUP => tray_menu(hwnd),
            _ => {}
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
            // a top-level window that is never shown (a message-only one can't own a menu)
            let hwnd = CreateWindowExW(
                0x80, // WS_EX_TOOLWINDOW: no taskbar button
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                0,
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

/// The icon embedded in the exe (resource 1), else Windows' generic one.
#[cfg(windows)]
fn app_icon() -> isize {
    // SAFETY: loading a shared icon resource; nothing to free.
    unsafe {
        let icon = LoadIconW(
            GetModuleHandleW(std::ptr::null()),
            std::ptr::without_provenance::<u16>(1), // MAKEINTRESOURCE(1)
        );
        if icon != 0 {
            icon
        } else {
            LoadIconW(0, std::ptr::without_provenance::<u16>(32512))
        }
    }
}

#[cfg(windows)]
fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

impl Tray {
    /// Put AgentDeck's icon in the tray: left click opens the window, right click has
    /// Open / Quit. Called once the main window exists.
    pub fn install(&mut self, ctx: &eframe::egui::Context, main: isize) {
        if let Ok(mut c) = CLICK.lock() {
            c.main = main;
            c.ctx = Some(ctx.clone());
        }
        #[cfg(windows)]
        {
            const NIM_ADD: u32 = 0;
            const NIF_MESSAGE: u32 = 1;
            const NIF_ICON: u32 = 2;
            const NIF_TIP: u32 = 4;
            if self.added {
                return;
            }
            if self.owner == 0 {
                self.owner = message_window();
            }
            if self.owner == 0 {
                return;
            }
            // SAFETY: zeroed C struct filled field by field; handles come from Windows.
            unsafe {
                let mut d: NotifyIconData = std::mem::zeroed();
                d.cb_size = std::mem::size_of::<NotifyIconData>() as u32;
                d.hwnd = self.owner;
                d.id = 1;
                d.callback_message = CALLBACK;
                d.icon = app_icon();
                copy_wide(&mut d.tip, "AgentDeck");
                d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                self.added = Shell_NotifyIconW(NIM_ADD, &d) != 0;
            }
        }
    }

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
        self.install(ctx, main);
        if let Ok(mut c) = CLICK.lock() {
            c.target = Some(target.to_string());
        }
        #[cfg(windows)]
        {
            const NIM_MODIFY: u32 = 1;
            const NIF_MESSAGE: u32 = 1;
            const NIF_ICON: u32 = 2;
            const NIF_TIP: u32 = 4;
            const NIF_INFO: u32 = 0x10;
            const NIIF_USER: u32 = 4;
            const NIIF_LARGE_ICON: u32 = 0x20;
            if !self.added {
                return false;
            }
            // SAFETY: zeroed C struct filled field by field; handles come from Windows.
            unsafe {
                let mut d: NotifyIconData = std::mem::zeroed();
                d.cb_size = std::mem::size_of::<NotifyIconData>() as u32;
                d.hwnd = self.owner;
                d.id = 1;
                d.callback_message = CALLBACK;
                let icon = app_icon();
                d.icon = icon;
                d.balloon_icon = icon;
                copy_wide(&mut d.tip, "AgentDeck");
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
