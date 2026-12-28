//! The code editor AgentDeck opens files and folders in (Settings → Editor): VS Code, Cursor,
//! Windsurf, Zed, or your own command (`rscode {file}`, `notepad++ -n{line} {file}`…).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

/// The editors AgentDeck knows: (setting value, name shown).
pub const KNOWN: [(&str, &str); 4] = [
    ("code", "VS Code"),
    ("cursor", "Cursor"),
    ("windsurf", "Windsurf"),
    ("zed", "Zed"),
];

/// The name to show for a setting value ("VS Code", or the command's first word).
pub fn name_of(spec: &str) -> String {
    let spec = spec.trim();
    if spec.is_empty() {
        return "VS Code".into();
    }
    KNOWN
        .iter()
        .find(|(id, _)| *id == spec)
        .map(|(_, n)| n.to_string())
        .unwrap_or_else(|| words(spec).first().cloned().unwrap_or_default())
}

/// Is the editor there to run?
pub fn found(spec: &str) -> bool {
    program(spec).is_some()
}

/// What to run: the program and its arguments, to open `file` (at `line`) and/or `folder`.
/// `None` when the editor isn't installed.
pub fn command(
    spec: &str,
    folder: Option<&Path>,
    file: Option<&Path>,
    line: Option<u32>,
) -> Option<(PathBuf, Vec<OsString>)> {
    let spec = spec.trim();
    let id = if spec.is_empty() { "code" } else { spec };
    let at = |f: &Path| -> OsString {
        let mut s = f.as_os_str().to_os_string();
        if let Some(l) = line {
            s.push(format!(":{l}"));
        }
        s
    };
    let prog = program(id)?;
    let mut args: Vec<OsString> = Vec::new();
    match id {
        // VS Code and its kin: the folder as the window, -g file:line to go to the line
        "code" | "cursor" | "windsurf" => {
            if let Some(d) = folder {
                args.push(d.into());
            }
            if let Some(f) = file {
                args.push("-g".into());
                args.push(at(f));
            }
        }
        "zed" => {
            if let Some(d) = folder {
                args.push(d.into());
            }
            if let Some(f) = file {
                args.push(at(f));
            }
        }
        _ => {
            // your own command: {file} {line} {folder} put in, else the file (or folder) last
            let w = words(id);
            let mut used = false;
            for a in w.iter().skip(1) {
                let has = a.contains("{file}") || a.contains("{folder}");
                used |= has;
                let a = a
                    .replace(
                        "{file}",
                        &file.map(|f| f.display().to_string()).unwrap_or_default(),
                    )
                    .replace(
                        "{folder}",
                        &folder.map(|f| f.display().to_string()).unwrap_or_default(),
                    )
                    .replace("{line}", &line.unwrap_or(1).to_string());
                if !a.is_empty() {
                    args.push(a.into());
                }
            }
            if !used {
                if let Some(p) = file.or(folder) {
                    args.push(p.into());
                }
            }
        }
    }
    Some((prog, args))
}

/// Open `file` (at `line`) and/or `folder` in the editor. Says what it did (for a note).
pub fn open(
    spec: &str,
    folder: Option<&Path>,
    file: Option<&Path>,
    line: Option<u32>,
) -> Result<String> {
    let name = name_of(spec);
    let Some((prog, args)) = command(spec, folder, file, line) else {
        bail!("{name} wasn't found on this PC (Settings → Editor picks another)");
    };
    // a .cmd / .bat too is started directly: Rust then escapes its arguments for cmd.exe
    // (and refuses ones it can't make safe), where a hand-made `cmd /c` line would let a
    // path's spaces, `&` or `|` through
    let mut c = std::process::Command::new(&prog);
    c.args(&args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW); // no console window
    }
    c.spawn()
        .map_err(|e| anyhow::anyhow!("couldn't start {name}: {e}"))?;
    let what = file
        .or(folder)
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(match line {
        Some(l) if file.is_some() => format!("Opening {what} at line {l} in {name}…"),
        _ => format!("Opening {what} in {name}…"),
    })
}

/// The program to run for an editor: found on PATH or where its installer puts it.
fn program(spec: &str) -> Option<PathBuf> {
    let spec = spec.trim();
    let id = if spec.is_empty() { "code" } else { spec };
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let first = |c: Vec<Option<PathBuf>>| c.into_iter().flatten().find(|p| p.is_file());
    // macOS: an editor in /Applications is often not on PATH (its shell command not installed)
    let mac = |app: &str, bin: &str| -> Option<PathBuf> {
        cfg!(target_os = "macos").then(|| {
            PathBuf::from(format!(
                "/Applications/{app}.app/Contents/Resources/app/bin/{bin}"
            ))
        })
    };
    match id {
        // the editor's own .exe starts much faster than its bin\*.cmd (a Node.js helper)
        "code" => first(vec![
            local
                .as_ref()
                .map(|d| d.join(r"Programs\Microsoft VS Code\Code.exe")),
            pf.as_ref().map(|d| d.join(r"Microsoft VS Code\Code.exe")),
            on_path("code"),
            mac("Visual Studio Code", "code"),
        ]),
        "cursor" => first(vec![
            local
                .as_ref()
                .map(|d| d.join(r"Programs\cursor\Cursor.exe")),
            on_path("cursor"),
            mac("Cursor", "cursor"),
        ]),
        "windsurf" => first(vec![
            local
                .as_ref()
                .map(|d| d.join(r"Programs\Windsurf\Windsurf.exe")),
            on_path("windsurf"),
            mac("Windsurf", "windsurf"),
        ]),
        "zed" => first(vec![
            local.as_ref().map(|d| d.join(r"Programs\Zed\Zed.exe")),
            on_path("zed"),
        ]),
        _ => {
            let w = words(id);
            let p = PathBuf::from(w.first()?);
            if p.is_file() {
                Some(p)
            } else {
                on_path(w.first()?)
            }
        }
    }
}

/// `name` (or name.exe / .cmd / .bat) in a folder of PATH; on Linux and macOS, `name` itself.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for d in std::env::split_paths(&path) {
        if !cfg!(windows) {
            let f = d.join(name);
            if crate::launch::runnable(&f) {
                return Some(f);
            }
            continue;
        }
        for ext in ["exe", "cmd", "bat"] {
            let f = d.join(format!("{name}.{ext}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// A command split into words, "quoted parts" kept whole.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in s.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_commands() {
        assert_eq!(name_of(""), "VS Code");
        assert_eq!(name_of("zed"), "Zed");
        assert_eq!(
            name_of("\"C:\\Tools\\My Editor\\ed.exe\" {file}"),
            "C:\\Tools\\My Editor\\ed.exe"
        );
        // your own command: a program that is there (cmd on Windows, sh elsewhere), placeholders
        // put in
        let (shell, flag, keep) = if cfg!(windows) {
            ("cmd", "/c", "/k")
        } else {
            ("sh", "-c", "-s")
        };
        let (p, a) = command(
            &format!("{shell} {flag} echo {{file}}:{{line}}"),
            None,
            Some(Path::new("src/main.rs")),
            Some(12),
        )
        .expect("the shell is on PATH");
        let name = p.file_stem().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(name, shell);
        assert_eq!(
            a,
            vec![OsString::from(flag), "echo".into(), "src/main.rs:12".into()]
        );
        // no placeholder: the file goes last
        let (_, a) = command(
            &format!("{shell} {keep}"),
            None,
            Some(Path::new("a.txt")),
            None,
        )
        .unwrap();
        assert_eq!(a, vec![OsString::from(keep), "a.txt".into()]);
        // not installed: None
        assert!(command("no-such-editor-xyz {file}", None, None, None).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_cmd_editor_gets_odd_file_names_whole() {
        let d = std::env::temp_dir().join(format!("agentdeck-edcmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // an "editor" that writes down the argument it got
        let bat = d.join("ed.bat");
        std::fs::write(&bat, "@>\"%~dp0got.txt\" echo %1\r\n").unwrap();
        let spec = format!("{} {{file}}", bat.display());
        let (prog, args) = command(&spec, None, Some(Path::new("a b & calc.txt")), None).unwrap();
        // started the way `open` starts it
        let st = std::process::Command::new(&prog)
            .args(&args)
            .status()
            .unwrap();
        assert!(st.success());
        let got = std::fs::read_to_string(d.join("got.txt")).unwrap();
        assert_eq!(got.trim(), "\"a b & calc.txt\"", "{got}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
