//! Secrets for `env_from = { NAME = "secret:<credential>" }`, read from the Windows
//! Credential Manager (generic credentials). Store one with:
//!   cmdkey /generic:<credential> /user:agentdeck /pass
//! (cmdkey prompts for the value, so it never lands in shell history.)

use anyhow::{bail, Result};

#[cfg(windows)]
pub fn read(name: &str) -> Result<String> {
    use std::ffi::c_void;
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct CredentialW {
        flags: u32,
        kind: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        blob_size: u32,
        blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn CredReadW(target: *const u16, kind: u32, flags: u32, out: *mut *mut CredentialW) -> i32;
        fn CredFree(buffer: *mut c_void);
    }
    const CRED_TYPE_GENERIC: u32 = 1;

    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut ptr: *mut CredentialW = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated UTF-16 target, out-pointer to a local; freed with CredFree.
    let ok = unsafe { CredReadW(wide.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) };
    if ok == 0 || ptr.is_null() {
        bail!("not found in Windows Credential Manager (add it with: cmdkey /generic:{name} /user:agentdeck /pass)");
    }
    // SAFETY: CredReadW succeeded, so ptr points to a CREDENTIALW whose blob has blob_size bytes.
    let bytes = unsafe {
        let c = &*ptr;
        let b = if c.blob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(c.blob, c.blob_size as usize).to_vec()
        };
        CredFree(ptr as *mut c_void);
        b
    };
    Ok(decode(&bytes))
}

#[cfg(not(windows))]
pub fn read(_name: &str) -> Result<String> {
    bail!("secrets are only supported on Windows for now")
}

/// cmdkey stores UTF-16; other tools store UTF-8. Accept both.
// Windows stores it as UTF-16 or UTF-8; other systems have no store yet (tests still use it)
#[cfg(any(windows, test))]
fn decode(bytes: &[u8]) -> String {
    if bytes.len().is_multiple_of(2) && bytes.len() >= 2 && bytes.chunks(2).any(|c| c[1] == 0) {
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        if let Ok(s) = String::from_utf16(&units) {
            return s;
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_both() {
        assert_eq!(super::decode("abc".as_bytes()), "abc");
        let w: Vec<u8> = "abc".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(super::decode(&w), "abc");
    }

    #[cfg(windows)]
    #[test]
    fn missing_secret_is_an_error() {
        assert!(super::read("agentdeck-test-does-not-exist-123").is_err());
    }
}
