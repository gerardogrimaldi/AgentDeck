//! Is this copy of AgentDeck running as an MSIX package (the Microsoft Store version)?
//!
//! The Store version is signed and updated by the Store, so the built-in updater is off and
//! "launch with Windows" uses the package's startup task (Settings > Apps > Startup) instead
//! of the HKCU Run key.

/// True when running from an MSIX package.
#[cfg(windows)]
pub fn is_packaged() -> bool {
    use std::sync::OnceLock;
    static PACKAGED: OnceLock<bool> = OnceLock::new();
    *PACKAGED.get_or_init(|| {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> i32;
        }
        const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;
        let mut len: u32 = 0;
        // SAFETY: asking for the length only (null buffer); the call writes `len`
        let rc = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
        rc != APPMODEL_ERROR_NO_PACKAGE
    })
}

#[cfg(not(windows))]
pub fn is_packaged() -> bool {
    false
}
