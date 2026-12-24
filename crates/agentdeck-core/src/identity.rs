//! AgentDeck's identity in Windows (its "AppUserModelID").
//!
//! Windows draws the small icon and the name at the top of a notification, and the taskbar
//! button's icon, from the identity of the program that sent it. With no identity of its own
//! it works one out from the program's path and remembers the icon it found there, so it
//! keeps showing an old icon after an update. With one, the icon comes from the registration
//! below, which points at a copy of the icon whose file name has the version in it: a path
//! Windows has never seen.
//!
//! Three parts have to agree, or the pinned taskbar button and the running window show as two
//! buttons: the window's process sets the identity ([`set_process_identity`]), the shortcuts
//! to the program carry the same one (stamped by `update::refresh_shortcut_icons`), and the
//! registry entry names it ([`register`]). The process only sets it once the shortcuts are
//! stamped ([`mark_ready`] / [`is_ready`]).

use std::path::Path;

/// The identity: the same text in the process, the shortcuts and the registry.
pub const AUMID: &str = "AgentDeck.App";

/// C# for PowerShell: writes and reads a shortcut's AppUserModel.ID.
pub const STAMP_CS: &str = r#"
using System;
using System.Runtime.InteropServices;
public static class AdAumid {
  [StructLayout(LayoutKind.Sequential, Pack = 4)] struct PK { public Guid f; public uint p; }
  [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  interface IPS {
    int GetCount(out uint c);
    int GetAt(uint i, out PK k);
    int GetValue(ref PK k, IntPtr v);
    int SetValue(ref PK k, IntPtr v);
    int Commit();
  }
  [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
  static extern int SHGetPropertyStoreFromParsingName(string path, IntPtr bc, int flags, ref Guid iid, out IPS store);
  [DllImport("ole32.dll")]
  static extern int PropVariantClear(IntPtr pv);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
  static extern uint GetLongPathNameW(string shortPath, System.Text.StringBuilder longPath, uint size);
  // the same file can be written as a short (8.3) or a long path: compare the long form
  public static string Long(string p) {
    if (String.IsNullOrEmpty(p)) return "";
    var sb = new System.Text.StringBuilder(1024);
    uint n = GetLongPathNameW(p, sb, 1024);
    return (n > 0 && n < 1024) ? sb.ToString() : p;
  }
  static PK Key() { return new PK { f = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), p = 5 }; }
  static IntPtr Blank() {
    IntPtr pv = Marshal.AllocCoTaskMem(32);
    for (int i = 0; i < 32; i += 8) Marshal.WriteInt64(pv, i, 0);
    return pv;
  }
  public static bool Set(string lnk, string id) {
    Guid iid = new Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99");
    IPS s;
    if (SHGetPropertyStoreFromParsingName(lnk, IntPtr.Zero, 2, ref iid, out s) != 0) return false;
    PK k = Key();
    IntPtr pv = Blank();
    try {
      Marshal.WriteInt16(pv, 0, 31); // VT_LPWSTR
      Marshal.WriteIntPtr(pv, 8, Marshal.StringToCoTaskMemUni(id));
      if (s.SetValue(ref k, pv) != 0) return false;
      return s.Commit() == 0;
    } finally { PropVariantClear(pv); Marshal.FreeCoTaskMem(pv); Marshal.ReleaseComObject(s); }
  }
  public static string Get(string lnk) {
    Guid iid = new Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99");
    IPS s;
    if (SHGetPropertyStoreFromParsingName(lnk, IntPtr.Zero, 0, ref iid, out s) != 0) return "";
    PK k = Key();
    IntPtr pv = Blank();
    try {
      if (s.GetValue(ref k, pv) != 0) return "";
      if (Marshal.ReadInt16(pv, 0) != 31) return "";
      return Marshal.PtrToStringUni(Marshal.ReadIntPtr(pv, 8)) ?? "";
    } finally { PropVariantClear(pv); Marshal.FreeCoTaskMem(pv); Marshal.ReleaseComObject(s); }
  }
}
"#;

#[cfg(windows)]
const KEY: &str = r"HKCU\Software\Classes\AppUserModelId\AgentDeck.App";

#[cfg(windows)]
fn reg(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(crate::util::CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Tell Windows the name and icon of [`AUMID`] (what a notification's header shows).
#[cfg(windows)]
pub fn register(icon: &Path) -> bool {
    let icon = icon.display().to_string();
    reg(&[
        "add",
        KEY,
        "/v",
        "DisplayName",
        "/t",
        "REG_SZ",
        "/d",
        "AgentDeck",
        "/f",
    ]) && reg(&[
        "add", KEY, "/v", "IconUri", "/t", "REG_SZ", "/d", &icon, "/f",
    ])
}

/// Take the registration away again (uninstall).
pub fn unregister() {
    #[cfg(windows)]
    {
        reg(&["delete", KEY, "/f"]);
    }
}

/// Give this process the identity, before its window opens.
pub fn set_process_identity() {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn SetCurrentProcessExplicitAppUserModelID(id: *const u16) -> i32;
        }
        let id: Vec<u16> = AUMID.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: a NUL-terminated UTF-16 string that outlives the call.
        unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
    }
}

fn marker(home: &Path) -> std::path::PathBuf {
    home.join("state").join("identity.json")
}

/// Remember that the shortcuts carry the identity, so the window may use it.
pub fn mark_ready(home: &Path) {
    let _ = std::fs::create_dir_all(home.join("state"));
    let _ = std::fs::write(marker(home), r#"{"ready":true}"#);
}

/// Whether the shortcuts were stamped (see the top of this file).
pub fn is_ready(home: &Path) -> bool {
    std::fs::read_to_string(marker(home))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v["ready"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_marker() {
        let home = std::env::temp_dir().join(format!("agentdeck-ident-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(!is_ready(&home));
        mark_ready(&home);
        assert!(is_ready(&home));
        let _ = std::fs::remove_dir_all(&home);
    }
}
