//! Web pages inside the window on Linux: WebKitGTK, each page a child of AgentDeck's window.
//! That needs an X11 window (under Wayland the app runs through XWayland). GTK runs on a thread
//! of its own, with its own loop, so the pages live and draw without AgentDeck redrawing its
//! window; the window's thread asks that thread for what it wants done.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use winit::platform::x11::register_xlib_error_hook;
use wry::raw_window_handle::{
    HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, WindowHandle,
    XlibWindowHandle,
};

static READY: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// The pages, and the profile they share (only the GTK thread touches them).
    static PAGES: RefCell<HashMap<u64, wry::WebView>> = RefCell::new(HashMap::new());
    static PROFILE: RefCell<Option<wry::WebContext>> = const { RefCell::new(None) };
}

/// Start GTK's thread. False without an X server: then no web tabs.
pub fn init() -> bool {
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    // GTK must use X11 too: a page can only be a child of a window of the same kind. Said to
    // GDK itself, not with GDK_BACKEND: consoles would inherit that and their programs with it.
    if std::env::var("GDK_BACKEND").is_ok_and(|v| !v.contains("x11")) {
        std::env::remove_var("GDK_BACKEND");
    }
    // WebKitGTK draws nothing but black with NVIDIA's driver and its DMA-BUF renderer
    // ("Failed to create GBM buffer"). A value you set yourself is kept.
    const DMABUF: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    if std::path::Path::new("/proc/driver/nvidia/version").exists()
        && std::env::var_os(DMABUF).is_none()
    {
        std::env::set_var(DMABUF, "1");
    }
    let (tx, rx) = mpsc::channel();
    let started = std::thread::Builder::new()
        .name("gtk".into())
        .spawn(move || {
            gtk::gdk::set_allowed_backends("x11");
            if gtk::init().is_err() {
                let _ = tx.send(false);
                return;
            }
            // answered from inside the loop: from then on work can be sent to it
            gtk::glib::idle_add_once(move || {
                let _ = tx.send(true);
            });
            gtk::main();
        });
    let ok = started.is_ok() && rx.recv_timeout(Duration::from_secs(10)) == Ok(true);
    READY.store(ok, Ordering::Relaxed);
    ok
}

pub fn ready() -> bool {
    READY.load(Ordering::Relaxed)
}

/// winit catches the X errors of every connection in the process, and fails making a window
/// (the space switcher) when GTK's connection had one, harmless to us (GLXBadWindow once a page
/// was shown). So errors of any connection but the window's own are left out.
pub fn keep_errors_apart(window: &impl HasDisplayHandle) {
    let Ok(RawDisplayHandle::Xlib(h)) = window.display_handle().map(|d| d.as_raw()) else {
        return;
    };
    let Some(ours) = h.display.map(|d| d.as_ptr() as usize) else {
        return;
    };
    register_xlib_error_hook(Box::new(move |_, error| {
        /// The start of Xlib's XErrorEvent.
        #[repr(C)]
        struct XError {
            kind: std::os::raw::c_int,
            display: *const std::ffi::c_void,
        }
        // SAFETY: Xlib hands its handler a valid XErrorEvent.
        let from = unsafe { (*error.cast::<XError>()).display } as usize;
        from != ours
    }));
}

/// Do `f` on the GTK thread, without waiting.
fn post(f: impl FnOnce() + Send + 'static) {
    if ready() {
        gtk::glib::MainContext::default().invoke(f);
    }
}

/// AgentDeck's X11 window, as the parent wry asks for.
struct Parent(std::os::raw::c_ulong);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = XlibWindowHandle::new(self.0).into();
        // SAFETY: AgentDeck's own window, there for as long as the app runs.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// What a page tells back (called on the GTK thread).
pub struct Told {
    pub title: Box<dyn Fn(String)>,
    pub load: Box<dyn Fn(bool, String)>,
    pub new_window: Box<dyn Fn(String)>,
}

/// A page living on the GTK thread. Dropping it closes it.
pub struct View(u64);

/// Make a page inside the window `parent`, out of sight until it is placed.
pub fn open(
    parent: std::os::raw::c_ulong,
    profile: std::path::PathBuf,
    url: String,
    init_js: String,
    told: impl FnOnce() -> Told + Send + 'static,
) -> Result<View, String> {
    if !ready() {
        return Err("Browser tabs need an X server (X11 or XWayland).".into());
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    post(move || {
        let told = told();
        let built = PROFILE.with_borrow_mut(|p| {
            let profile = p.get_or_insert_with(|| wry::WebContext::new(Some(profile)));
            let Told {
                title,
                load,
                new_window,
            } = told;
            wry::WebViewBuilder::new_with_web_context(profile)
                .with_url(&url)
                .with_bounds(rect((-32000, -32000, 1280, 900)))
                .with_devtools(true)
                .with_initialization_script_for_main_only(init_js, true)
                .with_document_title_changed_handler(title)
                .with_on_page_load_handler(move |ev, url| {
                    load(matches!(ev, wry::PageLoadEvent::Started), url)
                })
                .with_new_window_req_handler(move |url, _| {
                    new_window(url);
                    wry::NewWindowResponse::Deny
                })
                .build_as_child(&Parent(parent))
        });
        let _ = tx.send(match built {
            Ok(v) => {
                PAGES.with_borrow_mut(|m| m.insert(id, v));
                Ok(())
            }
            Err(e) => Err(format!(
                "Browser tabs need WebKitGTK (the libwebkit2gtk-4.1 package): {e}"
            )),
        });
    });
    rx.recv_timeout(Duration::from_secs(20))
        .map_err(|_| "the page took too long to start".to_string())??;
    Ok(View(id))
}

fn rect(b: (i32, i32, u32, u32)) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(b.0, b.1).into(),
        size: wry::dpi::PhysicalSize::new(b.2, b.3).into(),
    }
}

impl View {
    fn with(&self, f: impl FnOnce(&wry::WebView) + Send + 'static) {
        let id = self.0;
        post(move || {
            PAGES.with_borrow(|m| {
                if let Some(v) = m.get(&id) {
                    f(v);
                }
            })
        });
    }
    pub fn place(&self, b: (i32, i32, u32, u32)) {
        self.with(move |v| {
            let _ = v.set_bounds(rect(b));
        });
    }
    pub fn evaluate_script(&self, js: &str) -> Result<(), ()> {
        let js = js.to_string();
        self.with(move |v| {
            let _ = v.evaluate_script(&js);
        });
        Ok(())
    }
    pub fn load_url(&self, url: &str) -> Result<(), ()> {
        let url = url.to_string();
        self.with(move |v| {
            let _ = v.load_url(&url);
        });
        Ok(())
    }
    pub fn focus(&self) -> Result<(), ()> {
        self.with(|v| {
            let _ = v.focus();
        });
        Ok(())
    }
    pub fn focus_parent(&self) -> Result<(), ()> {
        self.with(|v| {
            let _ = v.focus_parent();
        });
        Ok(())
    }
    pub fn open_devtools(&self) {
        self.with(|v| v.open_devtools());
    }
}

impl Drop for View {
    fn drop(&mut self) {
        let id = self.0;
        post(move || {
            PAGES.with_borrow_mut(|m| m.remove(&id));
        });
    }
}
