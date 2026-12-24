//! What the installer actually does (per user, no admin rights).

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/agentdeck-app.exe"));
pub const CLI: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/agentdeck.exe"));
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SETUP_NAME: &str = "AgentDeck-Setup.exe";
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck";

pub fn has_payload() -> bool {
    !APP.is_empty() && !CLI.is_empty()
}

#[derive(Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub desktop: bool,
    pub start_menu: bool,
    pub path: bool,
    pub at_login: bool,
    pub open_after: bool,
}

pub fn default_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\AgentDeck"))
        .join("Programs")
        .join("AgentDeck")
}

/// Where AgentDeck is installed now (from the uninstall entry), if anywhere.
pub fn existing_dir() -> Option<PathBuf> {
    let out = hidden("reg")
        .args(["query", UNINSTALL_KEY, "/v", "InstallLocation"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("InstallLocation"))?;
    let v = line.split("REG_SZ").nth(1)?.trim();
    (!v.is_empty()).then(|| PathBuf::from(v))
}

fn hidden(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(agentdeck_core::util::CREATE_NO_WINDOW); // CREATE_NO_WINDOW
    }
    c
}

fn ps(script: &str) -> Result<()> {
    let out = hidden("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn desktop_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Desktop")
}

fn start_menu_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(r"Microsoft\Windows\Start Menu\Programs")
}

fn shortcut(lnk: &Path, target: &Path) -> Result<()> {
    ps(&format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut({}); $s.TargetPath={}; $s.WorkingDirectory=$env:USERPROFILE; $s.IconLocation={}; $s.Description='AgentDeck'; $s.Save()",
        ps_quote(&lnk.display().to_string()),
        ps_quote(&target.display().to_string()),
        ps_quote(&format!("{},0", target.display()))
    ))
}

fn path_add(dir: &Path) -> Result<()> {
    ps(&format!(
        "$d={}; $p=[Environment]::GetEnvironmentVariable('Path','User'); if (-not $p) {{ $p='' }}; \
         if (($p -split ';') -notcontains $d) {{ [Environment]::SetEnvironmentVariable('Path', (($p.TrimEnd(';')) + ';' + $d).TrimStart(';'), 'User') }}",
        ps_quote(&dir.display().to_string())
    ))
}

fn path_remove(dir: &Path) -> Result<()> {
    ps(&format!(
        "$d={}; $p=[Environment]::GetEnvironmentVariable('Path','User'); if ($p) {{ \
         [Environment]::SetEnvironmentVariable('Path', ((($p -split ';') | Where-Object {{ $_ -and $_ -ne $d }}) -join ';'), 'User') }}",
        ps_quote(&dir.display().to_string())
    ))
}

fn reg_add(name: &str, kind: &str, value: &str) -> Result<()> {
    let out = hidden("reg")
        .args([
            "add",
            UNINSTALL_KEY,
            "/v",
            name,
            "/t",
            kind,
            "/d",
            value,
            "/f",
        ])
        .output()?;
    if !out.status.success() {
        bail!("could not register the uninstaller ({name})");
    }
    Ok(())
}

/// Install with a progress callback: (step text, fraction 0..1).
pub fn install(o: &Options, step: &dyn Fn(&str, f32)) -> Result<()> {
    if !has_payload() {
        bail!("this is a development build of the installer without the app inside; use the AgentDeck-Setup.exe from a release");
    }
    step("Copying files…", 0.1);
    std::fs::create_dir_all(&o.dir).with_context(|| format!("creating {}", o.dir.display()))?;
    let work = std::env::temp_dir().join("agentdeck-setup");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let (app, cli) = (work.join("agentdeck-app.exe"), work.join("agentdeck.exe"));
    std::fs::write(&app, APP)?;
    std::fs::write(&cli, CLI)?;
    // the same swap the auto-update uses: works even if AgentDeck is open
    agentdeck_core::update::install(&[cli, app], &o.dir, "previous")?;
    let _ = std::fs::remove_dir_all(&work);
    agentdeck_core::update::cleanup_old(&o.dir);
    // keep a copy of this setup as the uninstaller
    if let Ok(me) = std::env::current_exe() {
        let dest = o.dir.join(SETUP_NAME);
        if me != dest {
            let _ = std::fs::copy(&me, &dest);
        }
    }
    let app_exe = o.dir.join("agentdeck-app.exe");

    step("Creating shortcuts…", 0.45);
    if o.desktop {
        shortcut(&desktop_dir().join("AgentDeck.lnk"), &app_exe)?;
    }
    if o.start_menu {
        shortcut(&start_menu_dir().join("AgentDeck.lnk"), &app_exe)?;
    }

    step("Setting up the command line…", 0.6);
    if o.path {
        path_add(&o.dir)?;
    }

    step("Registering AgentDeck in Windows…", 0.75);
    let size_kb = ((APP.len() + CLI.len()) / 1024).to_string();
    let uninstall = format!("\"{}\" --uninstall", o.dir.join(SETUP_NAME).display());
    reg_add("DisplayName", "REG_SZ", "AgentDeck")?;
    reg_add("DisplayVersion", "REG_SZ", VERSION)?;
    reg_add("Publisher", "REG_SZ", "AgentDeck")?;
    reg_add("DisplayIcon", "REG_SZ", &format!("{},0", app_exe.display()))?;
    reg_add("InstallLocation", "REG_SZ", &o.dir.display().to_string())?;
    reg_add("UninstallString", "REG_SZ", &uninstall)?;
    reg_add(
        "URLInfoAbout",
        "REG_SZ",
        "https://github.com/gerardogrimaldi/AgentDeck",
    )?;
    reg_add("EstimatedSize", "REG_DWORD", &size_kb)?;
    reg_add("NoModify", "REG_DWORD", "1")?;
    reg_add("NoRepair", "REG_DWORD", "1")?;

    // shortcuts keep the icon Windows cached for the exe's path: make it look again
    // (and carry AgentDeck's Windows identity, so the taskbar and notifications follow)
    if let Ok(home) = agentdeck_core::Home::locate() {
        agentdeck_core::update::refresh_shortcut_icons(&o.dir, &home.dir);
    }

    step("Applying options…", 0.9);
    // the app owns "launch with Windows" (it keeps the Run key in sync with its setting)
    let cli_exe = o.dir.join("agentdeck.exe");
    let _ = hidden(&cli_exe.display().to_string()).arg("init").output();
    if o.at_login {
        let _ = hidden(&cli_exe.display().to_string())
            .args(["set", "settings", "startup.launch_with_windows=true"])
            .output();
    }
    step("Done", 1.0);
    Ok(())
}

pub fn launch(dir: &Path) {
    let _ = Command::new(dir.join("agentdeck-app.exe")).spawn();
}

/// Is AgentDeck (the window) running from this folder?
pub fn app_running() -> bool {
    hidden("tasklist")
        .args(["/FI", "IMAGENAME eq agentdeck-app.exe", "/NH"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_lowercase()
                .contains("agentdeck-app.exe")
        })
        .unwrap_or(false)
}

/// Remove AgentDeck. Settings in Documents\AgentDeck are kept unless `delete_settings`.
pub fn uninstall(dir: &Path, delete_settings: bool, step: &dyn Fn(&str, f32)) -> Result<()> {
    step("Removing shortcuts…", 0.15);
    for lnk in [
        desktop_dir().join("AgentDeck.lnk"),
        start_menu_dir().join("AgentDeck.lnk"),
    ] {
        let _ = std::fs::remove_file(lnk);
    }
    step("Cleaning up the command line…", 0.35);
    let _ = path_remove(dir);
    step("Unregistering…", 0.55);
    let _ = hidden("reg")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "AgentDeck",
            "/f",
        ])
        .output();
    let _ = hidden("reg").args(["delete", UNINSTALL_KEY, "/f"]).output();
    agentdeck_core::identity::unregister();
    step("Removing files…", 0.75);
    for f in ["agentdeck-app.exe", "agentdeck.exe"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    // the copy of the icon the shortcuts used
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("agentdeck-") && name.ends_with(".ico") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    agentdeck_core::update::cleanup_old(dir);
    if delete_settings {
        if let Ok(home) = agentdeck_core::Home::locate() {
            let _ = std::fs::remove_dir_all(&home.dir);
        }
    }
    // this program is running from the folder: remove it (and the folder, if empty) right
    // after we exit. raw_arg passes the line to cmd exactly as written (no extra escaping).
    let line = format!(
        "/C ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
        dir.join(SETUP_NAME).display(),
        dir.display()
    );
    let mut c = hidden("cmd");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(&line);
    }
    let _ = c.spawn();
    step("Done", 1.0);
    Ok(())
}
