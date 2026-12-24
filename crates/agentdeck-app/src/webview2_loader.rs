//! WebView2's loader (`WebView2Loader.dll`), loaded when the first browser tab opens instead of
//! when AgentDeck starts.
//!
//! The WebView2 bindings import five functions from the loader DLL; with the GNU toolchain that
//! makes Windows refuse to start the program when the DLL isn't beside it (and an update from
//! an older AgentDeck copies only the two programs). These definitions take the imports' place
//! (`__imp_<name>` is what the bindings call through), so the program has no such import: each
//! loads the DLL on first use, from beside the program or else from the copy built in here
//! (written once to `%LOCALAPPDATA%\AgentDeck`), and calls the real function.

use std::ffi::c_void;
use std::sync::OnceLock;

type Hresult = i32;
/// "The system cannot find the file specified", when the loader can't be had.
const NOT_FOUND: Hresult = 0x8007_0002_u32 as i32;

/// The loader from Microsoft's WebView2 SDK (redistributable), copied in by build.rs.
const DLL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/WebView2Loader.dll"));

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

fn wide(p: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn module() -> Option<*mut c_void> {
    static LIB: OnceLock<usize> = OnceLock::new();
    let m = *LIB.get_or_init(|| {
        let mut places = Vec::new();
        if let Some(d) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(std::path::Path::to_path_buf))
        {
            places.push(d.join("WebView2Loader.dll"));
        }
        if let Some(d) = std::env::var_os("LOCALAPPDATA").filter(|_| !DLL.is_empty()) {
            let dir = std::path::PathBuf::from(d).join("AgentDeck");
            let f = dir.join(format!("WebView2Loader-{}.dll", DLL.len()));
            let same = std::fs::metadata(&f).is_ok_and(|m| m.len() == DLL.len() as u64);
            if same || (std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&f, DLL).is_ok()) {
                places.push(f);
            }
        }
        for p in places.iter().filter(|p| p.is_file()) {
            // SAFETY: a NUL-terminated path; LoadLibraryW returns null on failure.
            let h = unsafe { LoadLibraryW(wide(p).as_ptr()) };
            if !h.is_null() {
                return h as usize;
            }
        }
        0
    });
    (m != 0).then_some(m as *mut c_void)
}

/// The real function `name` (NUL-terminated) of the loader.
fn real(name: &[u8]) -> Option<*mut c_void> {
    let m = module()?;
    // SAFETY: a loaded module and a NUL-terminated name; null when not exported.
    let f = unsafe { GetProcAddress(m, name.as_ptr()) };
    (!f.is_null()).then_some(f)
}

macro_rules! forward {
    ($imp:ident, $name:ident, ($($arg:ident: $ty:ty),*)) => {
        #[no_mangle]
        #[allow(non_snake_case)]
        pub unsafe extern "system" fn $name($($arg: $ty),*) -> Hresult {
            match real(concat!(stringify!($name), "\0").as_bytes()) {
                Some(f) => {
                    // SAFETY: the loader's export of that name has this signature (WebView2 SDK).
                    let f: unsafe extern "system" fn($($ty),*) -> Hresult = unsafe { std::mem::transmute(f) };
                    unsafe { f($($arg),*) }
                }
                None => NOT_FOUND,
            }
        }
        #[no_mangle]
        #[used]
        static $imp: unsafe extern "system" fn($($ty),*) -> Hresult = $name;
    };
}

forward!(__imp_CompareBrowserVersions, CompareBrowserVersions, (a: *const u16, b: *const u16, r: *mut i32));
forward!(__imp_CreateCoreWebView2Environment, CreateCoreWebView2Environment, (h: *mut c_void));
forward!(
    __imp_CreateCoreWebView2EnvironmentWithOptions,
    CreateCoreWebView2EnvironmentWithOptions,
    (folder: *const u16, data: *const u16, options: *mut c_void, handler: *mut c_void)
);
forward!(
    __imp_GetAvailableCoreWebView2BrowserVersionString,
    GetAvailableCoreWebView2BrowserVersionString,
    (folder: *const u16, out: *mut *mut u16)
);
forward!(
    __imp_GetAvailableCoreWebView2BrowserVersionStringWithOptions,
    GetAvailableCoreWebView2BrowserVersionStringWithOptions,
    (folder: *const u16, options: *mut c_void, out: *mut *mut u16)
);

#[cfg(test)]
mod tests {
    #[test]
    fn the_loader_is_built_in() {
        // a release without it would have browser tabs that never open
        assert!(
            super::DLL.len() > 50_000,
            "WebView2Loader.dll wasn't found by build.rs"
        );
        assert_eq!(&super::DLL[..2], b"MZ");
    }
}
