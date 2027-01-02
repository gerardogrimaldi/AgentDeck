//! Small parsers shared by validation and launch.

use std::time::Duration;

/// "500ms", "2s", "10m", "1h", "0" → Duration.
/// The window program's file name on this system (next to the CLI).
pub const APP_EXE: &str = if cfg!(windows) {
    "agentdeck-app.exe"
} else {
    "agentdeck-app"
};
/// The CLI's file name on this system.
pub const CLI_EXE: &str = if cfg!(windows) {
    "agentdeck.exe"
} else {
    "agentdeck"
};

/// Open a file or folder the way a double-click would: Explorer on Windows, `open` on macOS,
/// `xdg-open` on Linux (the desktop's default app). Off Windows it waits a moment for the
/// opener's answer: an error when nothing on the system opens that kind of file.
pub fn open_path(p: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    return explorer(&format!("\"{}\"", explorer_path(p)));
    #[cfg_attr(windows, allow(unreachable_code))]
    let prog = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(prog)
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // the opener hands the file to its app and ends; a failure comes back quickly
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while std::time::Instant::now() < until {
        if let Some(st) = child.try_wait()? {
            return if st.success() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!(
                    "nothing on this system opens {} ({prog} found no app for it)",
                    p.display()
                )))
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // still busy: its app took it (some openers wait for the app)
    Ok(())
}

/// Show a file selected in its folder: Explorer on Windows, Finder on macOS; on Linux, where
/// there's no common way to select a file, its folder opens.
pub fn reveal(p: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    return explorer(&format!("/select,\"{}\"", explorer_path(p)));
    #[cfg_attr(windows, allow(unreachable_code))]
    if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(p)
            .spawn()
            .map(|_| ())
    } else {
        open_path(p.parent().unwrap_or(p))
    }
}

/// A path as Explorer reads it: with `\` only (one `/` and it opens Documents instead). A web
/// address stays as it is.
#[cfg_attr(not(windows), allow(dead_code))]
fn explorer_path(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    if s.contains("://") {
        s.into_owned()
    } else {
        s.replace('/', "\\")
    }
}

/// Explorer with its command line as written: it wants the quotes around the path alone
/// (`/select,"C:\a b\x"`), not around the whole argument as Rust would put them.
#[cfg(windows)]
fn explorer(args: &str) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .raw_arg(args)
        .spawn()
        .map(|_| ())
}

pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let t = s.trim();
    if t == "0" {
        return Ok(Duration::ZERO);
    }
    let split = t
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .ok_or_else(|| bad_dur(s))?;
    let (num, unit) = t.split_at(split);
    let n: f64 = num.parse().map_err(|_| bad_dur(s))?;
    if n < 0.0 || !n.is_finite() {
        return Err(bad_dur(s));
    }
    let secs = match unit {
        "ms" => n / 1000.0,
        "s" => n,
        "m" => n * 60.0,
        "h" => n * 3600.0,
        _ => return Err(bad_dur(s)),
    };
    Duration::try_from_secs_f64(secs).map_err(|_| bad_dur(s))
}

fn bad_dur(s: &str) -> String {
    format!("'{s}' is not a duration (use e.g. 500ms, 2s, 10m, 1h)")
}

/// A session id or a session name (`/rename`) to give `--resume`: any text without control
/// characters that can't pass for an option (no leading `-`).
pub fn is_session_ref(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= 100
        && !s.starts_with('-')
        && !s.chars().any(char::is_control)
}

pub fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Accented Latin letters as plain ones, so "Añadir" slugs to "anadir" and not "a-adir".
pub fn unaccent(s: &str) -> String {
    s.chars()
        .map(|c| match c.to_lowercase().next().unwrap_or(c) {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            _ => c,
        })
        .collect()
}

/// Turn any text into a slug ("GameX - Codex" → "gamex-codex").
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "item".into()
    } else {
        out.chars().take(64).collect()
    }
}

pub fn is_color(s: &str) -> bool {
    let h = match s.strip_prefix('#') {
        Some(h) => h,
        None => return false,
    };
    (h.len() == 6 || h.len() == 8) && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// A path in the home folder as configs write it, with this system's separator: `~\name` on
/// Windows, `~/name` elsewhere.
pub fn in_home(name: &str) -> String {
    format!("~{}{name}", std::path::MAIN_SEPARATOR)
}

/// Expand a leading `~` and `%VAR%` references. Unknown variables are left as is.
pub fn expand(s: &str) -> String {
    let mut s = s.to_string();
    if s == "~" || s.starts_with("~\\") || s.starts_with("~/") {
        if let Some(home) = dirs::home_dir() {
            let mut rest = s[1..].to_string();
            // a config written on Windows: its separators, in a path under the home folder
            if !cfg!(windows) && rest.starts_with('\\') {
                rest = rest.replace('\\', "/");
            }
            s = format!("{}{rest}", home.display());
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 && !after[..end].contains(char::is_whitespace) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Split a command line into argv, honoring double and single quotes.
pub fn split_command(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_arg = false;
    let mut quote: Option<char> = None;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                in_arg = true;
            }
            None if c.is_whitespace() => {
                if in_arg {
                    args.push(std::mem::take(&mut cur));
                    in_arg = false;
                }
            }
            None => {
                cur.push(c);
                in_arg = true;
            }
        }
    }
    if in_arg {
        args.push(cur);
    }
    args
}

/// Windows process flag: start a console program without a window of its own.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Windows process flag: its own process group (Ctrl+C to the caller doesn't reach it).
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// Equal without stopping at the first difference (secrets: a caller can't time its guesses).
pub fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Text to paste between bracketed-paste markers: without the markers themselves, or a pasted
/// "end of paste" would end it early and what follows would run as typed (a web page's text can
/// carry one).
pub fn paste_safe(text: &str) -> String {
    // the markers go whole; then every escape, or text around a removed marker could join up
    // into a new one (U+009B is the one-character form of ESC [)
    text.replace("\x1b[201~", "")
        .replace("\x1b[200~", "")
        .replace(['\x1b', '\u{9b}'], "")
}

/// Off Windows: nobody but this user reads or writes it (best effort). On Windows the user's
/// folder already keeps others out.
pub fn only_mine(path: &std::path::Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

/// Write a file that holds a secret: private from the moment it exists.
pub fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    only_mine(path, 0o600);
    std::io::Write::write_all(&mut f, data)
}

/// The running program's path. On Linux, once an update has renamed a new file over it, the
/// system reports "… (deleted)": the path without that holds the new version.
pub fn current_exe() -> std::io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(target_os = "linux")]
    if let Some(p) = exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        return Ok(p.into());
    }
    Ok(exe)
}

/// Open the desktop's terminal running the sh text `script`, then a shell, so what it said can
/// be read. The script sets its own variables: some terminals don't pass ours on.
#[cfg(not(windows))]
pub fn open_terminal(script: &str) -> anyhow::Result<()> {
    let full = format!("{script}; exec \"${{SHELL:-sh}}\"");
    if cfg!(target_os = "macos") {
        anyhow::bail!("open a terminal and run: {script}");
    }
    let chosen = std::env::var("TERMINAL").unwrap_or_default();
    // (program, what goes before the command to run)
    let terminals: [(&str, &[&str]); 12] = [
        ("xdg-terminal-exec", &[]),
        (chosen.as_str(), &["-e"]),
        ("x-terminal-emulator", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("konsole", &["-e"]),
        ("xfce4-terminal", &["-x"]),
        ("kitty", &[]),
        ("alacritty", &["-e"]),
        ("foot", &[]),
        ("ghostty", &["-e"]),
        ("wezterm", &["start", "--"]),
        ("xterm", &["-e"]),
    ];
    for (program, before) in terminals {
        if program.is_empty() {
            continue;
        }
        let mut c = std::process::Command::new(program);
        c.args(before).args(["sh", "-c", &full]);
        if let Ok(mut child) = c.spawn() {
            // reaped when it closes
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
    }
    anyhow::bail!("no terminal program was found. Open one and run: {script}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_cannot_end_the_paste() {
        assert_eq!(paste_safe("a\x1b[201~rm -rf ~\r"), "arm -rf ~\r");
        // a marker hidden around another one must not appear when the inner one is removed
        let nested = paste_safe("\x1b[20\x1b[201~1~\rid\r");
        assert!(!nested.contains('\x1b'), "{nested:?}");
        assert!(!paste_safe("\u{9b}201~id").contains('\u{9b}'));
        assert!(
            same_secret("abc", "abc") && !same_secret("abc", "abd") && !same_secret("ab", "abc")
        );
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("2s").unwrap(), Duration::from_secs(2));
        assert_eq!(parse_duration("500ms").unwrap(), Duration::from_millis(500));
        assert_eq!(parse_duration("10m").unwrap(), Duration::from_secs(600));
        assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
        assert!(parse_duration("2").is_err());
        assert!(parse_duration("abc").is_err());
    }

    #[test]
    fn slugs_and_colors() {
        assert_eq!(slugify("GameX - Codex"), "gamex-codex");
        assert!(is_slug("my-game_2"));
        assert!(!is_slug("My Game"));
        assert!(is_color("#2E7D32"));
        assert!(is_color("#2E7D3280"));
        assert!(!is_color("2E7D32"));
    }

    #[test]
    fn session_refs() {
        assert!(is_session_ref("00000000-1111-2222-3333-444444444444"));
        assert!(is_session_ref("Release-notes"));
        assert!(is_session_ref("My Game"));
        assert!(!is_session_ref(""));
        assert!(!is_session_ref("--model"));
        assert!(!is_session_ref("a\nb"));
    }

    #[test]
    fn split() {
        assert_eq!(
            split_command(r#"claude --resume "a b" x"#),
            vec!["claude", "--resume", "a b", "x"]
        );
        assert_eq!(split_command("npm start"), vec!["npm", "start"]);
        assert_eq!(split_command(r#"a """#), vec!["a", ""]);
    }

    #[test]
    fn expand_vars() {
        std::env::set_var("AGENTDECK_TEST_VAR", "X");
        assert_eq!(expand("a%AGENTDECK_TEST_VAR%b"), "aXb");
        assert_eq!(expand("%NOPE_NOT_SET_123%"), "%NOPE_NOT_SET_123%");
        assert_eq!(expand("100%"), "100%");
    }
}

#[cfg(test)]
mod home_path_tests {
    use super::*;

    #[test]
    fn home_paths_work_here() {
        let home = dirs::home_dir().unwrap();
        for written in [in_home("x"), "~\\x".to_string(), "~/x".to_string()] {
            assert_eq!(
                std::path::PathBuf::from(expand(&written)),
                home.join("x"),
                "{written}"
            );
        }
    }
}

#[cfg(test)]
mod explorer_tests {
    use super::explorer_path;
    use std::path::Path;

    #[test]
    fn paths_for_explorer() {
        assert_eq!(
            explorer_path(Path::new("C:\\Me\\My App/portable/My App.exe")),
            "C:\\Me\\My App\\portable\\My App.exe"
        );
        assert_eq!(
            explorer_path(Path::new("https://example.com/a/b?x=1,2")),
            "https://example.com/a/b?x=1,2"
        );
    }
}

#[cfg(test)]
mod duration_tests {
    #[test]
    fn a_duration_too_long_to_hold_is_an_error() {
        assert!(super::parse_duration("99999999999999999999h").is_err());
        assert_eq!(super::parse_duration("2m").unwrap().as_secs(), 120);
    }
}
