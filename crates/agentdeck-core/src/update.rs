//! Self-update from GitHub Releases (Windows and Linux).
//!
//! 1. `check()` asks the GitHub API for the latest release of this repo and compares versions.
//! 2. `download()` fetches `AgentDeck-vX.Y.Z-windows-x64.zip` and verifies it against the
//!    `.sha256` published with it (nothing is installed if they don't match).
//! 3. `install()` replaces `agentdeck.exe` and `agentdeck-app.exe` next to the running program.
//!    Running .exe files can't be overwritten on Windows but can be renamed, so the current ones
//!    become `*.exe.old-<version>` and the new ones are copied in; on any error the old ones are
//!    put back. The running window keeps the old version until it restarts.
//! 4. `cleanup_old()` removes the `*.exe.old*` copies on a later start (locked ones are skipped).
//!
//! On Linux the download is the release's `.tar.gz`, and each new program is renamed over the
//! old one (a running program keeps its own copy). `util::current_exe` still finds it by name.
//!
//! Only this repository is ever contacted; only HTTPS; no personal data is sent.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const REPO: &str = "gerardogrimaldi/AgentDeck";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
#[cfg(windows)]
const BINARIES: [&str; 2] = ["agentdeck.exe", "agentdeck-app.exe"];
#[cfg(not(windows))]
const BINARIES: [&str; 2] = ["agentdeck", "agentdeck-app"];

/// How the release file for this system ends; None where AgentDeck can't update itself.
fn asset_suffix() -> Option<&'static str> {
    if cfg!(windows) {
        Some("-windows-x64.zip")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("-linux-x64.tar.gz")
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Available {
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub page: String,
    /// Release date, YYYY-MM-DD (empty when unknown).
    pub published: String,
    zip_url: String,
    sha_url: Option<String>,
    pub size: u64,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// "2026-12-18T15:58:01Z" → "2026-12-18".
fn day(ts: Option<&str>) -> String {
    ts.and_then(|t| t.get(..10)).unwrap_or_default().to_string()
}

/// A published release: its notes, date and page.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseInfo {
    pub version: String,
    pub notes: String,
    pub published: String,
    pub page: String,
}

/// Where all releases are listed.
pub fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

/// The release of one version (e.g. "0.1.22"), for its notes and date.
pub fn release(version: &str) -> Result<ReleaseInfo> {
    let tag = format!("v{}", version.trim_start_matches('v'));
    let url = format!("https://api.github.com/repos/{REPO}/releases/tags/{tag}");
    let mut resp = agent()
        .get(&url)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
        .with_context(|| format!("asking GitHub for release {tag}"))?;
    let text = resp
        .body_mut()
        .read_to_string()
        .context("reading GitHub's answer")?;
    let rel: GhRelease =
        serde_json::from_str(&text).context("GitHub's answer was not a release")?;
    Ok(ReleaseInfo {
        version: rel.tag_name.trim_start_matches('v').to_string(),
        notes: rel.body.unwrap_or_default(),
        published: day(rel.published_at.as_deref()),
        page: rel.html_url,
    })
}

/// "v1.2.3" / "1.2.3" → (1, 2, 3). Anything after a '-' is ignored.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let core = s.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    Some((
        it.next()??,
        it.next().unwrap_or(Some(0))?,
        it.next().unwrap_or(Some(0))?,
    ))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into()
}

fn user_agent() -> String {
    format!("AgentDeck-updater/{CURRENT}")
}

/// The latest published release, if it is newer than this build.
pub fn check() -> Result<Option<Available>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = match agent()
        .get(&url)
        .header("User-Agent", &user_agent())
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(r) => r,
        // no release published yet
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => {
            return Err(anyhow::Error::new(e)
                .context(format!("asking GitHub for the latest release ({url})")))
        }
    };
    let text = resp
        .body_mut()
        .read_to_string()
        .context("reading GitHub's answer")?;
    let rel: GhRelease =
        serde_json::from_str(&text).context("GitHub's answer was not a release")?;
    if rel.draft || rel.prerelease || !is_newer(&rel.tag_name, CURRENT) {
        return Ok(None);
    }
    // nothing to offer where no release is built (macOS, ARM Linux)
    let Some(suffix) = asset_suffix() else {
        return Ok(None);
    };
    // (the Linux archive is also there without a version in its name: not that one)
    let wanted = format!("AgentDeck-{}{suffix}", rel.tag_name);
    let Some(zip) = rel.assets.iter().find(|a| a.name == wanted) else {
        // the Linux build is added a few minutes after the release appears
        if cfg!(windows) {
            bail!("release {} has no Windows zip", rel.tag_name);
        }
        return Ok(None);
    };
    let sha = rel
        .assets
        .iter()
        .find(|a| a.name == format!("{}.sha256", zip.name));
    Ok(Some(Available {
        version: rel.tag_name.trim_start_matches('v').to_string(),
        tag: rel.tag_name.clone(),
        notes: rel.body.unwrap_or_default(),
        page: rel.html_url,
        published: day(rel.published_at.as_deref()),
        zip_url: zip.browser_download_url.clone(),
        sha_url: sha.map(|a| a.browser_download_url.clone()),
        size: zip.size,
    }))
}

/// Download and verify the release zip into `dir`. `progress(done, total)` is called as it goes.
pub fn download(av: &Available, dir: &Path, progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let expected = match &av.sha_url {
        Some(u) => {
            let mut r = agent()
                .get(u)
                .header("User-Agent", &user_agent())
                .call()
                .context("downloading the checksum")?;
            let t = r.body_mut().read_to_string()?;
            Some(
                t.split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase(),
            )
        }
        None => None,
    };
    let Some(expected) = expected.filter(|e| e.len() == 64) else {
        bail!("the release has no valid .sha256 file; not installing an unverified download");
    };
    let mut resp = agent()
        .get(&av.zip_url)
        .header("User-Agent", &user_agent())
        .call()
        .context("downloading the update")?;
    let mut reader = resp
        .body_mut()
        .with_config()
        .limit(512 * 1024 * 1024)
        .reader();
    let path = dir.join(format!(
        "AgentDeck-{}{}",
        av.tag,
        asset_suffix().unwrap_or(".zip")
    ));
    let mut file = std::fs::File::create(&path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        std::io::Write::write_all(&mut file, &buf[..n])?;
        done += n as u64;
        progress(done, av.size);
    }
    drop(file);
    let got = hex(&hasher.finalize());
    if got != expected {
        let _ = std::fs::remove_file(&path);
        bail!("the download is corrupt (SHA-256 {got} ≠ {expected}); nothing was installed");
    }
    Ok(path)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Extract the two binaries from the zip into `dir/new`.
#[cfg(windows)]
pub fn extract(zip_path: &Path, dir: &Path) -> Result<Vec<PathBuf>> {
    let out = dir.join("new");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out)?;
    let mut archive =
        zip::ZipArchive::new(std::fs::File::open(zip_path)?).context("opening the zip")?;
    let mut got = Vec::new();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i)?;
        let entry = f.name()?.to_string();
        let name = Path::new(&entry)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if BINARIES.contains(&name.as_str()) {
            let dest = out.join(&name);
            let mut w = std::fs::File::create(&dest)?;
            std::io::copy(&mut f, &mut w)?;
            got.push(dest);
        }
    }
    for b in BINARIES {
        if !got
            .iter()
            .any(|p| p.file_name().and_then(|n| n.to_str()) == Some(b))
        {
            bail!("the update zip has no {b}");
        }
    }
    Ok(got)
}

/// Extract the two binaries from the `.tar.gz` into `dir/new`, with the system's `tar`.
#[cfg(not(windows))]
pub fn extract(archive: &Path, dir: &Path) -> Result<Vec<PathBuf>> {
    let out = dir.join("new");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out)?;
    let status = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(&out)
        .status()
        .context("running tar")?;
    if !status.success() {
        bail!("tar could not unpack the download");
    }
    // the programs are in the one folder the archive holds
    let folder = std::fs::read_dir(&out)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .context("the update archive is empty")?;
    BINARIES
        .iter()
        .map(|b| {
            let f = folder.join(b);
            if !f.is_file() {
                bail!("the update archive has no {b}");
            }
            Ok(f)
        })
        .collect()
}

/// Rename each new program over the old one, which is kept until both are in place.
#[cfg(not(windows))]
pub fn install(new_files: &[PathBuf], install_dir: &Path, old_version: &str) -> Result<()> {
    let mut kept: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| -> Result<()> {
        for src in new_files {
            let name = src.file_name().context("bad file")?.to_string_lossy();
            let target = install_dir.join(&*name);
            let fresh = install_dir.join(format!("{name}.new"));
            std::fs::copy(src, &fresh).with_context(|| format!("writing {}", fresh.display()))?;
            if target.exists() {
                let old = install_dir.join(format!("{name}.old-{old_version}"));
                std::fs::copy(&target, &old)
                    .with_context(|| format!("keeping a copy of {}", target.display()))?;
                kept.push((old, target.clone()));
            }
            std::fs::rename(&fresh, &target)
                .with_context(|| format!("writing {}", target.display()))?;
        }
        Ok(())
    })();
    for src in new_files {
        if let Some(name) = src.file_name() {
            let _ =
                std::fs::remove_file(install_dir.join(format!("{}.new", name.to_string_lossy())));
        }
    }
    if let Err(e) = result {
        for (old, target) in &kept {
            let _ = std::fs::rename(old, target);
        }
        return Err(e.context("update rolled back; the previous version is still installed"));
    }
    for (old, _) in kept {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// Swap the new binaries into `install_dir` (the folder of the running program).
#[cfg(windows)]
pub fn install(new_files: &[PathBuf], install_dir: &Path, old_version: &str) -> Result<()> {
    let stamp = format!(
        "{old_version}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut placed: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<()> {
        for src in new_files {
            let name = src.file_name().context("bad file")?;
            let target = install_dir.join(name);
            if target.exists() {
                let old = install_dir.join(format!("{}.old-{stamp}", name.to_string_lossy()));
                std::fs::rename(&target, &old)
                    .with_context(|| format!("moving {} aside", target.display()))?;
                moved.push((old, target.clone()));
            }
            std::fs::copy(src, &target).with_context(|| format!("writing {}", target.display()))?;
            placed.push(target);
        }
        Ok(())
    })();
    if let Err(e) = result {
        // roll back: remove what was placed, put the old ones back
        for p in &placed {
            if !moved.iter().any(|(_, t)| t == p) {
                let _ = std::fs::remove_file(p);
            }
        }
        for (old, target) in moved.iter().rev() {
            let _ = std::fs::remove_file(target);
            let _ = std::fs::rename(old, target);
        }
        return Err(e.context("update rolled back; the previous version is still installed"));
    }
    Ok(())
}

/// Tell Windows' shell that icons changed, so shortcuts, the taskbar and Explorer show the
/// app's new icon now instead of the one cached for its path (no Explorer restart).
pub fn refresh_shell_icons() {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn SHChangeNotify(event: i32, flags: u32, item1: *const u8, item2: *const u8);
        }
        const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
        const SHCNF_FLUSH: u32 = 0x1000;
        // SAFETY: SHCNE_ASSOCCHANGED takes no items, so both pointers are null.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_FLUSH,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
    }
}

/// The app icon, written beside the program under a name with the version in it.
#[cfg(windows)]
const ICON: &[u8] = include_bytes!("../../../assets/agentdeck.ico");

/// The folders with shortcuts a person (or the installer) made: desktop, Start menu, taskbar.
#[cfg(windows)]
fn shortcut_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = dirs::desktop_dir() {
        v.push(d);
    }
    if let Some(d) = dirs::data_dir() {
        v.push(d.join(r"Microsoft\Windows\Start Menu\Programs"));
        v.push(d.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"));
    }
    v
}

/// Windows remembers the icon of a shortcut by the path it comes from, and keeps showing
/// the old picture after the file at that path changed. So the shortcuts that run
/// `install_dir`'s program are pointed at a copy of the icon whose name has this version in
/// it: a path Windows has never seen, so it must read the icon fresh. Whatever icon such a
/// shortcut had before is replaced. Returns how many were changed.
#[cfg(windows)]
fn retarget_shortcut_icons(install_dir: &Path, folders: &[PathBuf]) -> Option<usize> {
    use std::os::windows::process::CommandExt;
    const SCRIPT: &str = r#"
$app = $env:AD_APP; $ico = $env:AD_ICO; $aumid = $env:AD_AUMID
$sh = New-Object -ComObject WScript.Shell
$n = 0; $failed = 0
foreach ($d in ($env:AD_DIRS -split '\|')) {
  if (-not $d -or -not (Test-Path -LiteralPath $d)) { continue }
  Get-ChildItem -LiteralPath $d -Filter *.lnk -Recurse -ErrorAction SilentlyContinue | ForEach-Object {
    try {
      $s = $sh.CreateShortcut($_.FullName)
      if ([AdAumid]::Long($s.TargetPath) -ine [AdAumid]::Long($app)) { return }
      $changed = $false
      if ($s.IconLocation -ne "$ico,0") { $s.IconLocation = "$ico,0"; $s.Save(); $changed = $true }
      if ([AdAumid]::Get($_.FullName) -ne $aumid) {
        if ([AdAumid]::Set($_.FullName, $aumid)) { $changed = $true } else { $failed++ }
      }
      if ($changed) { $n++ }
    } catch { $failed++ }
  }
}
Write-Output "$n $failed"
"#;
    let ico = install_dir.join(format!("agentdeck-{CURRENT}.ico"));
    if std::fs::read(&ico).ok().as_deref() != Some(ICON) && std::fs::write(&ico, ICON).is_err() {
        return None;
    }
    let joined = folders
        .iter()
        .map(|f| f.display().to_string())
        .collect::<Vec<_>>()
        .join("|");
    let script = format!(
        "Add-Type -TypeDefinition @'\n{}\n'@\n{SCRIPT}",
        crate::identity::STAMP_CS
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .env("AD_APP", install_dir.join("agentdeck-app.exe"))
        .env("AD_ICO", &ico)
        .env("AD_AUMID", crate::identity::AUMID)
        .env("AD_DIRS", joined)
        .creation_flags(crate::util::CREATE_NO_WINDOW) // no console window
        .output();
    // "<changed> <failed>": fine when nothing failed
    let result = out.ok().filter(|o| o.status.success()).and_then(|o| {
        let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let mut it = text.split_whitespace().map(|n| n.parse::<usize>().ok());
        match (it.next().flatten(), it.next().flatten()) {
            (Some(changed), Some(0)) => Some(changed),
            _ => None,
        }
    });
    // the copies of the icon from earlier versions are no use any more (deleted only once
    // the shortcuts are known to have moved on)
    if let (true, Ok(rd)) = (result.is_some(), std::fs::read_dir(install_dir)) {
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with("agentdeck-") && name.ends_with(".ico") && e.path() != ico {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    result
}

/// Make the shortcuts to the program in `install_dir` show this version's icon and carry
/// AgentDeck's Windows identity (see `retarget_shortcut_icons` and the `identity` module),
/// register the identity's name and icon, and tell Windows' shell icons changed. `home` is
/// the config folder, where it is noted that the identity may be used.
pub fn refresh_shortcut_icons(install_dir: &Path, home: &Path) {
    #[cfg(windows)]
    {
        let stamped = retarget_shortcut_icons(install_dir, &shortcut_dirs()).is_some();
        let ico = install_dir.join(format!("agentdeck-{CURRENT}.ico"));
        if stamped && crate::identity::register(&ico) {
            crate::identity::mark_ready(home);
        }
    }
    #[cfg(not(windows))]
    let _ = (install_dir, home);
    refresh_shell_icons();
}

/// Whether `install_dir` is the folder the setup registered in Windows' "Installed apps", as
/// opposed to a build run from a folder of its own (a test copy, `cargo run`).
pub fn is_installed(install_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck";
        let Ok(out) = std::process::Command::new("reg")
            .args(["query", KEY, "/v", "InstallLocation"])
            .creation_flags(crate::util::CREATE_NO_WINDOW)
            .output()
        else {
            return false;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let registered = text
            .lines()
            .find(|l| l.contains("InstallLocation"))
            .and_then(|l| l.split("REG_SZ").nth(1))
            .map(|v| v.trim().to_lowercase());
        registered.as_deref() == Some(install_dir.display().to_string().to_lowercase().as_str())
    }
    #[cfg(not(windows))]
    {
        let _ = install_dir;
        false
    }
}

/// If AgentDeck was installed with the setup into `install_dir`, show the new version in
/// Windows' "Installed apps" and refresh the icons Windows shows for it (best effort).
pub fn refresh_registration(install_dir: &Path, version: &str) {
    refresh_shell_icons();
    #[cfg(windows)]
    {
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck";
        let Ok(out) = std::process::Command::new("reg")
            .args(["query", KEY, "/v", "InstallLocation"])
            .output()
        else {
            return;
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let registered = text
            .lines()
            .find(|l| l.contains("InstallLocation"))
            .and_then(|l| l.split("REG_SZ").nth(1))
            .map(|v| v.trim().to_lowercase());
        if registered.as_deref() == Some(install_dir.display().to_string().to_lowercase().as_str())
        {
            let _ = std::process::Command::new("reg")
                .args([
                    "add",
                    KEY,
                    "/v",
                    "DisplayVersion",
                    "/t",
                    "REG_SZ",
                    "/d",
                    version,
                    "/f",
                ])
                .output();
        }
    }
    #[cfg(not(windows))]
    let _ = (install_dir, version);
}

/// Delete `agentdeck*.exe.old*` copies next to the program (skips ones still in use).
pub fn cleanup_old(install_dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(install_dir) else {
        return 0;
    };
    let mut n = 0;
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("agentdeck")
            && name.contains(".exe.old")
            && std::fs::remove_file(e.path()).is_ok()
        {
            n += 1;
        }
    }
    n
}

/// Folder of the running program (where the binaries are installed).
pub fn install_dir() -> Result<PathBuf> {
    let exe = crate::util::current_exe()?;
    Ok(exe.parent().context("no parent folder")?.to_path_buf())
}

/// A new folder for one download, private to this user. One with a fixed name in `/tmp` could
/// be made first by another user, who could then swap the programs before they are installed.
pub fn work_dir() -> Result<PathBuf> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    let dir = std::env::temp_dir().join(format!("agentdeck-update-{}", hex(&b)));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        make.mode(0o700);
    }
    // fails if it is already there: never someone else's
    make.create(&dir)
        .with_context(|| format!("making {}", dir.display()))?;
    Ok(dir)
}

/// Size and time of each program in `dir`: they change when AgentDeck is updated.
pub fn programs_stamp(dir: &Path) -> Vec<Option<(u64, std::time::SystemTime)>> {
    BINARIES
        .iter()
        .map(|b| {
            let m = std::fs::metadata(dir.join(b)).ok()?;
            Some((m.len(), m.modified().ok()?))
        })
        .collect()
}

/// The version of the program now in `dir`, if it is newer than this one: AgentDeck was
/// updated from outside this window (`agentdeck update`, the installer).
pub fn newer_installed(dir: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(dir.join(crate::util::CLI_EXE));
    cmd.arg("--version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    newer_version(&String::from_utf8_lossy(&out.stdout))
}

/// The version in `agentdeck --version`'s answer, if newer than this build.
fn newer_version(answer: &str) -> Option<String> {
    let v = answer.split_whitespace().last()?;
    is_newer(v, CURRENT).then(|| v.to_string())
}

/// check → download → extract → install. Returns the installed version, or None if up to date.
pub fn update_now(progress: &dyn Fn(u64, u64)) -> Result<Option<String>> {
    let Some(av) = check()? else { return Ok(None) };
    let dir = work_dir()?;
    let zip = download(&av, &dir, progress)?;
    let files = extract(&zip, &dir)?;
    let target = install_dir()?;
    install(&files, &target, CURRENT)?;
    refresh_registration(&target, &av.version);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(Some(av.version))
}

/// The first time this version runs, tell Windows to refresh its icons (see
/// [`refresh_shell_icons`]). An update done by an older version can't do it itself: that
/// version doesn't know how, so the new one does it when it starts. Remembered in
/// `state/icons.json`. Returns whether it refreshed.
pub fn refresh_icons_once(home: &Path) -> bool {
    let f = home.join("state").join("icons.json");
    let done = std::fs::read_to_string(&f)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["version"].as_str().map(String::from));
    if done.as_deref() == Some(CURRENT) {
        return false;
    }
    refresh_shell_icons();
    let _ = std::fs::create_dir_all(home.join("state"));
    let _ = std::fs::write(&f, serde_json::json!({ "version": CURRENT }).to_string());
    true
}

/// Whether to check automatically now (at most once a day). Remembered in `state/update.json`.
pub fn due(home: &Path) -> bool {
    let f = home.join("state").join("update.json");
    let last = std::fs::read_to_string(&f)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["last_check"].as_u64())
        .unwrap_or(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now.saturating_sub(last) > 20 * 3600
}

pub fn mark_checked(home: &Path) {
    let dir = home.join("state");
    let _ = std::fs::create_dir_all(&dir);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = std::fs::write(
        dir.join("update.json"),
        serde_json::json!({ "last_check": now }).to_string(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn shortcuts_get_a_new_icon_path() {
        let base = std::env::temp_dir().join(format!("agentdeck-lnk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (inst, shortcuts) = (base.join("inst"), base.join("lnk"));
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::create_dir_all(&shortcuts).unwrap();
        let app = inst.join("agentdeck-app.exe");
        std::fs::write(&app, "x").unwrap();
        let other = base.join("other.exe");
        std::fs::write(&other, "x").unwrap();
        let ps = |script: &str| {
            let o = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", script])
                .output()
                .unwrap();
            assert!(o.status.success());
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        // two shortcuts to our program (the program's icon, and some other icon), one to some
        // other program
        let make = |name: &str, target: &Path, icon: &str| {
            ps(&format!(
                "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath='{}'; $s.IconLocation='{}'; $s.Save()",
                shortcuts.join(name).display(),
                target.display(),
                icon
            ));
        };
        make("ours.lnk", &app, &format!("{},0", app.display()));
        make("custom.lnk", &app, r"C:\Windows\System32\shell32.dll,3");
        make("other.lnk", &other, &format!("{},0", other.display()));
        let changed = retarget_shortcut_icons(&inst, std::slice::from_ref(&shortcuts));
        assert_eq!(changed, Some(2));
        let icon_of = |name: &str| {
            ps(&format!(
                "(New-Object -ComObject WScript.Shell).CreateShortcut('{}').IconLocation",
                shortcuts.join(name).display()
            ))
        };
        let ico = inst.join(format!("agentdeck-{CURRENT}.ico"));
        // (the temp folder can be written with short names, so compare only the end)
        let want = format!("agentdeck-{CURRENT}.ico,0").to_lowercase();
        assert!(icon_of("ours.lnk").to_lowercase().ends_with(&want));
        assert!(
            icon_of("custom.lnk").to_lowercase().ends_with(&want),
            "another icon is replaced too"
        );
        assert!(icon_of("other.lnk").contains("other.exe"));
        assert!(ico.is_file());
        // the shortcuts to our program carry the identity, the other one does not
        let aumid_of = |name: &str| {
            ps(&format!(
                "Add-Type -TypeDefinition @'\n{}\n'@; [AdAumid]::Get('{}')",
                crate::identity::STAMP_CS,
                shortcuts.join(name).display()
            ))
        };
        assert_eq!(aumid_of("ours.lnk"), crate::identity::AUMID);
        assert_eq!(aumid_of("custom.lnk"), crate::identity::AUMID);
        assert_eq!(aumid_of("other.lnk"), "");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn icons_refresh_once_per_version() {
        let home = std::env::temp_dir().join(format!("agentdeck-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert!(
            refresh_icons_once(&home),
            "first run of this version refreshes"
        );
        assert!(!refresh_icons_once(&home), "and only once");
        std::fs::write(
            home.join("state").join("icons.json"),
            r#"{"version":"0.0.1"}"#,
        )
        .unwrap();
        assert!(refresh_icons_once(&home), "a new version refreshes again");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(not(windows))]
    #[test]
    fn an_update_replaces_both_programs() {
        let base = std::env::temp_dir().join(format!("agentdeck-targz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (pack, inst) = (base.join("pack/AgentDeck-v9"), base.join("inst"));
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::create_dir_all(&inst).unwrap();
        for b in BINARIES {
            std::fs::write(pack.join(b), "new").unwrap();
            std::fs::write(inst.join(b), "old").unwrap();
        }
        let archive = base.join("a.tar.gz");
        let made = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(base.join("pack"))
            .arg("AgentDeck-v9")
            .status()
            .unwrap();
        assert!(made.success());
        let files = extract(&archive, &base.join("work")).unwrap();
        install(&files, &inst, "1.0.0").unwrap();
        for b in BINARIES {
            assert_eq!(std::fs::read_to_string(inst.join(b)).unwrap(), "new");
        }
        assert_eq!(
            std::fs::read_dir(&inst).unwrap().count(),
            2,
            "nothing left over"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn notices_a_newer_program() {
        assert_eq!(newer_version("agentdeck 999.0.0\n"), Some("999.0.0".into()));
        assert_eq!(newer_version(&format!("agentdeck {CURRENT}\n")), None);
        assert_eq!(newer_version("agentdeck 0.0.1"), None);
        assert_eq!(newer_version(""), None);
    }

    #[test]
    fn each_download_gets_a_private_folder() {
        let (a, b) = (work_dir().unwrap(), work_dir().unwrap());
        assert_ne!(a, b);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&a).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir(a);
        let _ = std::fs::remove_dir(b);
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.2"), Some((0, 2, 0)));
        assert_eq!(parse_version("v1.0.0-beta.1"), Some((1, 0, 0)));
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[cfg(windows)]
    #[test]
    fn extract_install_rollback_cleanup() {
        let base = std::env::temp_dir().join(format!("agentdeck-upd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let inst = base.join("bin");
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::write(inst.join("agentdeck.exe"), "old cli").unwrap();
        std::fs::write(inst.join("agentdeck-app.exe"), "old app").unwrap();

        // build a release-like zip
        let zip_path = base.join("rel.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (n, c) in [
                ("AgentDeck-v9.9.9-windows-x64/agentdeck.exe", "new cli"),
                ("AgentDeck-v9.9.9-windows-x64/agentdeck-app.exe", "new app"),
                ("AgentDeck-v9.9.9-windows-x64/README.md", "x"),
            ] {
                z.start_file(n, o).unwrap();
                std::io::Write::write_all(&mut z, c.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        let files = extract(&zip_path, &base.join("work")).unwrap();
        assert_eq!(files.len(), 2);
        install(&files, &inst, "0.1.0").unwrap();
        assert_eq!(
            std::fs::read_to_string(inst.join("agentdeck.exe")).unwrap(),
            "new cli"
        );
        assert_eq!(
            std::fs::read_to_string(inst.join("agentdeck-app.exe")).unwrap(),
            "new app"
        );
        let olds = std::fs::read_dir(&inst)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains(".old-")
            })
            .count();
        assert_eq!(olds, 2);
        assert_eq!(cleanup_old(&inst), 2);

        // a missing source file makes install fail and roll back
        let bad = vec![files[0].clone(), base.join("does-not-exist.exe")];
        assert!(install(&bad, &inst, "9.9.9").is_err());
        assert_eq!(
            std::fs::read_to_string(inst.join("agentdeck.exe")).unwrap(),
            "new cli",
            "rolled back"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
