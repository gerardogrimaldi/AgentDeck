//! Self-update from GitHub Releases (Windows).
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
//! Only this repository is ever contacted; only HTTPS; no personal data is sent.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const REPO: &str = "gerardogrimaldi/AgentDeck";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const BINARIES: [&str; 2] = ["agentdeck.exe", "agentdeck-app.exe"];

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
    let zip = rel
        .assets
        .iter()
        .find(|a| a.name.ends_with("-windows-x64.zip"))
        .with_context(|| format!("release {} has no Windows zip", rel.tag_name))?;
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
    let path = dir.join(format!("AgentDeck-{}.zip", av.tag));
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

/// Swap the new binaries into `install_dir` (the folder of the running program).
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

/// If AgentDeck was installed with the setup into `install_dir`, show the new version in
/// Windows' "Installed apps" (best effort).
pub fn refresh_registration(install_dir: &Path, version: &str) {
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
    let exe = std::env::current_exe()?;
    Ok(exe.parent().context("no parent folder")?.to_path_buf())
}

/// Folder for downloads.
pub fn work_dir() -> PathBuf {
    std::env::temp_dir().join("agentdeck-update")
}

/// check → download → extract → install. Returns the installed version, or None if up to date.
pub fn update_now(progress: &dyn Fn(u64, u64)) -> Result<Option<String>> {
    let Some(av) = check()? else { return Ok(None) };
    let dir = work_dir();
    let zip = download(&av, &dir, progress)?;
    let files = extract(&zip, &dir)?;
    let target = install_dir()?;
    install(&files, &target, CURRENT)?;
    refresh_registration(&target, &av.version);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(Some(av.version))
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
