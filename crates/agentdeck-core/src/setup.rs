//! Installing the coding agents AgentDeck runs: what they are, each maker's own installer,
//! whether the program is there, and re-reading PATH after an install.

use crate::launch::which;
use std::path::{Path, PathBuf};

/// An agent AgentDeck can install for you.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Claude,
    Codex,
}

pub const ALL: [Setup; 2] = [Setup::Claude, Setup::Codex];

impl Setup {
    pub fn name(self) -> &'static str {
        match self {
            Setup::Claude => "Claude Code",
            Setup::Codex => "Codex CLI",
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Setup::Claude => "claude",
            Setup::Codex => "codex",
        }
    }

    /// Who makes it, and what signing in needs.
    pub fn about(self) -> &'static str {
        match self {
            Setup::Claude => "By Anthropic. Needs a paid Claude plan or an API key.",
            Setup::Codex => "By OpenAI. Sign in with ChatGPT or an API key.",
        }
    }

    /// The maker's install script.
    fn script(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Setup::Claude, true) => "https://claude.ai/install.ps1",
            (Setup::Claude, false) => "https://claude.ai/install.sh",
            (Setup::Codex, true) => "https://chatgpt.com/codex/install.ps1",
            (Setup::Codex, false) => "https://chatgpt.com/codex/install.sh",
        }
    }

    /// The command as the maker's own instructions give it (shown before it runs).
    pub fn command(self) -> String {
        if cfg!(windows) {
            format!("irm {} | iex", self.script())
        } else {
            let shell = match self {
                Setup::Claude => "bash",
                Setup::Codex => "sh",
            };
            format!("curl -fsSL {} | {shell}", self.script())
        }
    }

    /// The program and arguments that run `command` in a console.
    pub fn installer(self) -> (PathBuf, Vec<String>) {
        let (shell, args): (&str, &[&str]) = if cfg!(windows) {
            (
                "powershell",
                &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command"],
            )
        } else {
            ("sh", &["-c"])
        };
        let program = which(shell, Path::new(".")).unwrap_or_else(|| PathBuf::from(shell));
        let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        args.push(self.command());
        (program, args)
    }

    /// Where the program is, if it is installed.
    pub fn installed(self) -> Option<PathBuf> {
        which(self.program(), Path::new("."))
    }

    /// The command that starts it (to sign in).
    pub fn starter(self) -> Option<(PathBuf, Vec<String>)> {
        let path = self.installed()?;
        let script = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        Some(if cfg!(windows) && script {
            // npm installs a .cmd, which only cmd can run
            let shell = which("cmd", Path::new(".")).unwrap_or_else(|| "cmd".into());
            (shell, vec!["/c".into(), path.display().to_string()])
        } else {
            (path, Vec::new())
        })
    }

    /// The email it is signed in with.
    pub fn login(self) -> Option<String> {
        match self {
            Setup::Claude => crate::accounts::claude_login(None),
            Setup::Codex => crate::accounts::codex_login(None),
        }
    }
}

/// The user's own folder, where the installers and the sign-in run.
pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| ".".into())
}

/// Add to this process's PATH the folders Windows has on it now (an installer adds to the
/// saved PATH, which programs already running don't see) and `~/.local/bin`, where the
/// native installers put programs. Call before starting threads that read the environment.
pub fn refresh_path() {
    let now = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&now).collect();
    let mut added = saved_path();
    if let Some(local) = dirs::home_dir().map(|h| h.join(".local").join("bin")) {
        if local.is_dir() {
            added.push(local);
        }
    }
    let before = dirs.len();
    merge(&mut dirs, added);
    if dirs.len() != before {
        if let Ok(path) = std::env::join_paths(dirs) {
            std::env::set_var("PATH", path);
        }
    }
}

/// Append the folders not already there (compared as Windows does: case and a final
/// separator don't matter).
fn merge(dirs: &mut Vec<PathBuf>, more: Vec<PathBuf>) {
    let key = |p: &Path| {
        let s = p.to_string_lossy();
        let s = s.trim_end_matches(['\\', '/']);
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    for d in more {
        if !d.as_os_str().is_empty() && !dirs.iter().any(|x| key(x) == key(&d)) {
            dirs.push(d);
        }
    }
}

/// The PATH saved in the registry: the PC's, then the user's.
#[cfg(windows)]
fn saved_path() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
        (HKEY_CURRENT_USER, "Environment"),
    ]
    .into_iter()
    .filter_map(|(root, key)| registry_string(root, key, "Path"))
    .flat_map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
    .collect()
}

#[cfg(not(windows))]
fn saved_path() -> Vec<PathBuf> {
    Vec::new()
}

/// A text value of the registry, with its %VARIABLES% filled in.
#[cfg(windows)]
fn registry_string(
    root: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    name: &str,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    let mut buf = vec![0u16; 32 * 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: the strings end in 0, and `bytes` is the size of `buf`
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name.as_ptr(),
            // REG_EXPAND_SZ comes back expanded
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let len = (bytes as usize / 2).min(buf.len());
    Some(up_to_nul(&buf[..len]))
}

/// The text before the first 0. A saved PATH can have one in the middle (left by whatever
/// edited it); Windows stops there, and a variable can't be set to a text that holds one.
#[cfg(windows)]
fn up_to_nul(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_added_once() {
        let mut dirs = vec![PathBuf::from("/a/bin")];
        merge(
            &mut dirs,
            vec!["/a/bin/".into(), "".into(), "/b".into(), "/b".into()],
        );
        assert_eq!(dirs, vec![PathBuf::from("/a/bin"), PathBuf::from("/b")]);
    }

    #[test]
    fn the_shown_command_is_the_one_run() {
        for a in ALL {
            assert_eq!(a.installer().1.last(), Some(&a.command()));
            assert!(a.command().contains("https://"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn text_stops_at_the_first_nul() {
        let wide: Vec<u16> = "C:\\a;C:\\b\\\0junk\0".encode_utf16().collect();
        assert_eq!(up_to_nul(&wide), "C:\\a;C:\\b\\");
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_saved_path() {
        // every Windows PC has System32 on the machine's PATH
        assert!(saved_path()
            .iter()
            .any(|p| p.to_string_lossy().to_lowercase().contains("system32")));
    }
}
