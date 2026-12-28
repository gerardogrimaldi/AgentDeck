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
    fn GetPhysicalCursorPos(p: *mut [i32; 2]) -> i32;
    fn RegisterHotKey(hwnd: isize, id: i32, mods: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
    fn GetForegroundWindow() -> isize;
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
/// "Use this hotkey" (wparam = modifiers, lparam = key), sent to our hidden window.
#[cfg(windows)]
const SET_HOTKEY: u32 = 0x8002;

/// Did the last hotkey register? (false: another program has it)
static HOTKEY_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn hotkey_ok() -> bool {
    HOTKEY_OK.load(std::sync::atomic::Ordering::Relaxed)
}

/// "ctrl+space", "ctrl+alt+a", "win+shift+f5"… → (modifiers, virtual key). None if not a key.
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    const ALT: u32 = 1;
    const CTRL: u32 = 2;
    const SHIFT: u32 = 4;
    const WIN: u32 = 8;
    let mut mods = 0;
    let mut key = None;
    for part in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= CTRL,
            "alt" => mods |= ALT,
            "shift" => mods |= SHIFT,
            "win" | "windows" | "super" => mods |= WIN,
            k => {
                let vk = match k {
                    "space" => 0x20,
                    "tab" => 0x09,
                    "enter" | "return" => 0x0D,
                    "esc" | "escape" => 0x1B,
                    "`" | "backtick" | "grave" => 0xC0,
                    "home" => 0x24,
                    "end" => 0x23,
                    "insert" | "ins" => 0x2D,
                    _ if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
                        k.as_bytes()[0].to_ascii_uppercase() as u32
                    }
                    _ if k.starts_with('f') => match k[1..].parse::<u32>() {
                        Ok(n) if (1..=24).contains(&n) => 0x6F + n,
                        _ => return None,
                    },
                    _ => return None,
                };
                if key.replace(vk).is_some() {
                    return None; // two keys
                }
            }
        }
    }
    // a bare letter would take that key from every program: ask for a modifier
    key.filter(|_| mods != 0).map(|k| (mods, k))
}

/// Show or hide AgentDeck from anywhere with this key ("" = no key).
pub fn set_hotkey(spec: &str) {
    #[cfg(windows)]
    {
        let owner = OWNER.load(std::sync::atomic::Ordering::Relaxed);
        if owner == 0 {
            return;
        }
        let (mods, vk) = parse_hotkey(spec).unwrap_or((0, 0));
        // SAFETY: a message to our own hidden window; it registers on its own thread.
        unsafe {
            PostMessageW(owner, SET_HOTKEY, mods as usize, vk as isize);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let ok = crate::x11_hotkey::set(parse_hotkey(spec), toggle_window);
        HOTKEY_OK.store(ok, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = spec;
}

/// Whether a show/hide hotkey can work here (Windows, and X11 sessions on Linux).
pub fn hotkey_supported() -> bool {
    #[cfg(target_os = "linux")]
    return crate::x11_hotkey::supported();
    #[cfg(not(target_os = "linux"))]
    cfg!(windows)
}

/// The hotkey on Linux: as on Windows, the app opens the space switcher.
#[cfg(target_os = "linux")]
fn toggle_window() {
    let Some(ctx) = CLICK.lock().ok().and_then(|c| c.ctx.clone()) else {
        return;
    };
    let (focused, minimized) = ctx.input(|i| (i.viewport().focused, i.viewport().minimized));
    let before = if HIDDEN.load(std::sync::atomic::Ordering::Relaxed) {
        Before::Hidden
    } else if minimized == Some(true) {
        Before::Minimized
    } else if focused == Some(true) {
        Before::InFront
    } else {
        Before::Behind
    };
    if let Ok(mut c) = CLICK.lock() {
        c.hotkey = Some(before);
    }
    ctx.request_repaint();
}

/// The window is hidden in the tray (Linux: egui doesn't say).
#[cfg(target_os = "linux")]
static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Our hidden window (for set_hotkey).
#[cfg(windows)]
static OWNER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The hotkey: let the app open the space switcher (its own window; AgentDeck's window is
/// only brought up once a space is picked).
#[cfg(windows)]
fn toggle_window() {
    let main = CLICK.lock().map(|c| c.main).unwrap_or(0);
    if main == 0 {
        return;
    }
    // SAFETY: plain queries on our own window.
    let before = unsafe {
        if IsWindowVisible(main) == 0 {
            Before::Hidden
        } else if IsIconic(main) != 0 {
            Before::Minimized
        } else if GetForegroundWindow() == main {
            Before::InFront
        } else {
            Before::Behind
        }
    };
    let ctx = match CLICK.lock() {
        Ok(mut c) => {
            c.hotkey = Some(before);
            c.ctx.clone()
        }
        Err(_) => None,
    };
    if let Some(c) = ctx {
        c.request_repaint();
    }
}

/// Bring AgentDeck's window to the front (shown, restored).
pub fn show_main() {
    bring_up();
}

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
    /// Spaces for the tray menu: (id, name, panes running), kept current by the app.
    spaces: Vec<(String, String, usize)>,
    /// A space action picked in the tray menu: (space id, what).
    space_action: Option<(String, SpaceAction)>,
    /// The hotkey was pressed: Some(how the window was just before).
    hotkey: Option<Before>,
}

/// How the window was when the hotkey brought it up (to put it back on Esc).
// macOS has no hotkey yet (docs/PORTING.md)
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Before {
    InFront,
    Hidden,
    Minimized,
    Behind,
}

/// The hotkey was pressed since the last call, and how the window was before it.
pub fn take_hotkey() -> Option<Before> {
    CLICK.lock().ok().and_then(|mut c| c.hotkey.take())
}

/// What the tray menu can do with a space.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SpaceAction {
    Open,
    Start,
    Stop,
}

/// The spaces the tray menu lists (id, name, panes running).
pub fn set_spaces(spaces: Vec<(String, String, usize)>) {
    if let Ok(mut c) = CLICK.lock() {
        c.spaces = spaces;
    }
}

/// A space action picked in the tray menu since the last call.
pub fn take_space_action() -> Option<(String, SpaceAction)> {
    CLICK.lock().ok().and_then(|mut c| c.space_action.take())
}

/// There's a tray icon to come back from (Windows always; Linux when the desktop has a tray).
pub fn has_tray() -> bool {
    #[cfg(target_os = "linux")]
    return TRAY_UP.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_os = "linux"))]
    cfg!(windows)
}

/// Hide the main window to the tray (AgentDeck keeps running). Off Windows only when a tray
/// icon is up (Linux), else nothing: the window would be lost.
pub fn hide_to_tray() {
    #[cfg(target_os = "linux")]
    if TRAY_UP.load(std::sync::atomic::Ordering::Relaxed) {
        if let Some(c) = CLICK.lock().ok().and_then(|c| c.ctx.clone()) {
            HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed);
            c.send_viewport_cmd(eframe::egui::ViewportCommand::Visible(false));
        }
    }
    #[cfg(windows)]
    {
        let main = CLICK.lock().map(|c| c.main).unwrap_or(0);
        if main != 0 {
            // SAFETY: our own window.
            unsafe {
                ShowWindow(main, 0); // SW_HIDE
            }
        }
    }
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
    spaces: Vec::new(),
    space_action: None,
    hotkey: None,
});

/// "Quit AgentDeck" was picked in the tray menu since the last call.
pub fn take_quit() -> bool {
    CLICK
        .lock()
        .map(|mut c| std::mem::take(&mut c.quit))
        .unwrap_or(false)
}

/// Off Windows: the window shown, restored and focused through egui, and the app woken up.
#[cfg(not(windows))]
pub fn bring_up() {
    if let Some(c) = CLICK.lock().ok().and_then(|c| c.ctx.clone()) {
        use eframe::egui::ViewportCommand;
        #[cfg(target_os = "linux")]
        HIDDEN.store(false, std::sync::atomic::Ordering::Relaxed);
        c.send_viewport_cmd(ViewportCommand::Visible(true));
        c.send_viewport_cmd(ViewportCommand::Minimized(false));
        c.send_viewport_cmd(ViewportCommand::Focus);
        c.request_repaint();
    }
}

/// Wake the app up so it sees what the tray picked.
#[cfg(target_os = "linux")]
fn wake() {
    if let Some(c) = CLICK.lock().ok().and_then(|c| c.ctx.clone()) {
        c.request_repaint();
    }
}
/// The spaces the tray menu lists: (id, name, panes running).
#[cfg(target_os = "linux")]
pub fn tray_spaces() -> Vec<(String, String, usize)> {
    CLICK.lock().map(|c| c.spaces.clone()).unwrap_or_default()
}
/// A space's Open, Start or Stop was picked in the tray menu.
#[cfg(target_os = "linux")]
pub fn pick_space(id: &str, what: SpaceAction) {
    if let Ok(mut c) = CLICK.lock() {
        c.space_action = Some((id.to_string(), what));
    }
    if what == SpaceAction::Open {
        bring_up();
    } else {
        wake();
    }
}
/// Pause or resume notifications from the tray menu.
#[cfg(target_os = "linux")]
pub fn toggle_paused() {
    set_paused(!paused());
    if let Ok(mut c) = CLICK.lock() {
        c.paused_changed = true;
    }
    wake();
}
/// Settings… in the tray menu.
#[cfg(target_os = "linux")]
pub fn pick_settings() {
    if let Ok(mut c) = CLICK.lock() {
        c.settings = true;
    }
    bring_up();
}
/// Quit AgentDeck in the tray menu (the window shows: closing may ask about running panes).
#[cfg(target_os = "linux")]
pub fn pick_quit() {
    if let Ok(mut c) = CLICK.lock() {
        c.quit = true;
    }
    bring_up();
}

/// A tray icon is up on Linux (hiding the window is only safe then: the icon brings it back).
#[cfg(target_os = "linux")]
static TRAY_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The Linux tray's panel came or went.
#[cfg(target_os = "linux")]
pub fn tray_shown(up: bool) {
    TRAY_UP.store(up, std::sync::atomic::Ordering::Relaxed);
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
    let spaces = CLICK.lock().map(|c| c.spaces.clone()).unwrap_or_default();
    // one submenu per space: Open, and Start or Stop
    let labels: Vec<(Vec<u16>, bool)> = spaces
        .iter()
        .map(|(_, name, n)| {
            let t = if *n > 0 {
                format!("{name}  ({n} running)")
            } else {
                name.clone()
            };
            (w(&t), *n > 0)
        })
        .collect();
    let (open_w, start_w, stop_w, spaces_w) = (w("Open"), w("Start"), w("Stop"), w("Spaces"));
    // SAFETY: a menu made, shown and destroyed here; our own window owns it.
    let picked = unsafe {
        let m = CreatePopupMenu();
        if m == 0 {
            return;
        }
        const MF_POPUP: u32 = 0x10;
        const MF_GRAYED: u32 = 1;
        AppendMenuW(m, MF_STRING, 1, first.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        if labels.is_empty() {
            AppendMenuW(m, MF_STRING | MF_GRAYED, 0, spaces_w.as_ptr());
        }
        for (i, (label, running)) in labels.iter().enumerate() {
            let sub = CreatePopupMenu();
            let base = 100 + i * 3;
            AppendMenuW(sub, MF_STRING, base, open_w.as_ptr());
            if *running {
                AppendMenuW(sub, MF_STRING, base + 2, stop_w.as_ptr());
            } else {
                AppendMenuW(sub, MF_STRING, base + 1, start_w.as_ptr());
            }
            AppendMenuW(m, MF_POPUP, sub as usize, label.as_ptr());
        }
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING, 3, settings.as_ptr());
        AppendMenuW(m, MF_STRING, 4, pause.as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(m, MF_STRING, 2, quit.as_ptr());
        // where the mouse is now (the right-click on the icon); the app is DPI aware, so
        // physical pixels are what the menu expects
        let mut pt = [0i32; 2];
        GetPhysicalCursorPos(&mut pt);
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
        n if n >= 100 && ((n - 100) / 3) < spaces.len() as i32 => {
            let (id, ..) = &spaces[((n - 100) / 3) as usize];
            let what = match (n - 100) % 3 {
                0 => SpaceAction::Open,
                1 => SpaceAction::Start,
                _ => SpaceAction::Stop,
            };
            if let Ok(mut c) = CLICK.lock() {
                c.space_action = Some((id.clone(), what));
            }
            if what == SpaceAction::Open {
                bring_up();
            } else {
                wake();
            }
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
    const WM_HOTKEY: u32 = 0x312;
    const MOD_NOREPEAT: u32 = 0x4000;
    if msg == WM_HOTKEY {
        toggle_window();
        return 0;
    }
    if msg == SET_HOTKEY {
        // SAFETY: our own window, on its own thread (hotkeys belong to the registering thread).
        unsafe {
            UnregisterHotKey(hwnd, 1);
            let ok = w == 0 || RegisterHotKey(hwnd, 1, w as u32 | MOD_NOREPEAT, l as u32) != 0;
            HOTKEY_OK.store(ok, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(c) = CLICK.lock().ok().and_then(|c| c.ctx.clone()) {
            c.request_repaint();
        }
        return 0;
    }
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
            OWNER.store(hwnd, std::sync::atomic::Ordering::Relaxed);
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
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
pub struct Tray {
    /// Our hidden window that owns the icon (0 until the first notification).
    owner: isize,
    added: bool,
    /// The tooltip last set (only changes are sent to Windows).
    tip: String,
    /// The Linux tray icon, once put up.
    #[cfg(target_os = "linux")]
    linux: Option<ksni::blocking::Handle<crate::tray_linux::DeckTray>>,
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
        #[cfg(target_os = "linux")]
        if !self.added {
            // tried once: a desktop with no tray (plain GNOME) just has none
            self.added = true;
            self.linux = crate::tray_linux::spawn();
            TRAY_UP.store(self.linux.is_some(), std::sync::atomic::Ordering::Relaxed);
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

    /// The text shown when the mouse rests on the tray icon.
    pub fn set_tip(&mut self, tip: &str) {
        #[cfg(windows)]
        {
            const NIM_MODIFY: u32 = 1;
            const NIF_TIP: u32 = 4;
            if !self.added || self.tip == tip {
                return;
            }
            self.tip = tip.to_string();
            // SAFETY: zeroed C struct filled field by field; our own icon.
            unsafe {
                let mut d: NotifyIconData = std::mem::zeroed();
                d.cb_size = std::mem::size_of::<NotifyIconData>() as u32;
                d.hwnd = self.owner;
                d.id = 1;
                d.flags = NIF_TIP;
                copy_wide(&mut d.tip, tip);
                Shell_NotifyIconW(NIM_MODIFY, &d);
            }
        }
        #[cfg(target_os = "linux")]
        if self.tip != tip {
            self.tip = tip.to_string();
            if let Some(h) = &self.linux {
                let t = tip.to_string();
                h.update(move |tray| tray.tip = t);
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = tip;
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
                copy_wide(
                    &mut d.tip,
                    if self.tip.is_empty() {
                        "AgentDeck"
                    } else {
                        &self.tip
                    },
                );
                d.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
                copy_wide(&mut d.info_title, title);
                copy_wide(&mut d.info, if body.is_empty() { " " } else { body });
                d.info_flags = NIIF_USER | NIIF_LARGE_ICON;
                Shell_NotifyIconW(NIM_MODIFY, &d) != 0
            }
        }
        #[cfg(not(windows))]
        {
            let _ = main;
            desktop_notification(title, body)
        }
    }
}

/// A desktop notification off Windows. Linux: notify-send (libnotify), whose "Open" action
/// (a click) brings the window up on that console, as on Windows. macOS: osascript (shown;
/// a click there opens Script Editor's owner, not the console). False when neither runs.
#[cfg(not(windows))]
fn desktop_notification(title: &str, body: &str) -> bool {
    use std::process::{Command, Stdio};
    if cfg!(target_os = "macos") {
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        return Command::new("osascript")
            .arg("-e")
            .arg(format!(
                "display notification \"{}\" with title \"{}\"",
                q(body),
                q(title)
            ))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok();
    }
    let child = Command::new("notify-send")
        .args([
            "--app-name=AgentDeck",
            "--action=default=Open",
            "--wait",
            "--",
        ])
        .arg(title)
        .arg(body)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(child) = child else {
        return false;
    };
    // it waits for a click or for the notification to close: off the window's thread
    std::thread::spawn(move || {
        let Ok(out) = child.wait_with_output() else {
            return;
        };
        if String::from_utf8_lossy(&out.stdout).trim() == "default" {
            if let Ok(mut c) = CLICK.lock() {
                c.clicked = c.target.clone();
            }
            bring_up();
        }
    });
    true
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

#[cfg(test)]
mod tests {
    use super::parse_hotkey;

    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("ctrl+space"), Some((2, 0x20)));
        assert_eq!(parse_hotkey("Ctrl + Alt + A"), Some((3, 0x41)));
        assert_eq!(parse_hotkey("win+shift+f5"), Some((12, 0x74)));
        assert_eq!(parse_hotkey("ctrl+`"), Some((2, 0xC0)));
        assert_eq!(parse_hotkey("a"), None, "needs a modifier");
        assert_eq!(parse_hotkey("ctrl+a+b"), None);
        assert_eq!(parse_hotkey(""), None);
        assert_eq!(parse_hotkey("ctrl+nope"), None);
    }
}
