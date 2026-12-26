//! Read-only metrics from local and explicitly enabled remote environments.
use crate::model::{Config, Remote};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const INTERVAL: u64 = 5;
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sample {
    pub at: u64,
    pub cpu: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub disk_available: Option<u64>,
    pub disk_total: Option<u64>,
}
impl Sample {
    pub fn stale(&self, at: u64) -> bool {
        at.saturating_sub(self.at) >= INTERVAL * 2
    }
    pub fn nightglass(&self) -> Value {
        let gb = 1073741824.;
        let mem = self.memory_total.zip(self.memory_used);
        let disk = self.disk_total.zip(self.disk_available);
        json!({"at":self.at*1000,"fail":false,"data":{
            "cpu":self.cpu.map(f32::round),
            "memPct":mem.map(|(t,u)|(u as f64*100./t as f64).round()),
            "memText":mem.map(|(t,u)|format!("{:.1}/{:.1} GB",u as f64/gb,t as f64/gb)),
            "diskPct":disk.map(|(t,a)|((t-a) as f64*100./t as f64).round()),
            "diskTotal":self.disk_total.map(|t|t as f64/gb),"diskFree":self.disk_available.map(|a|a as f64/gb),
            "diskText":disk.map(|(t,a)|format!("{:.1}/{:.1} GB",(t-a) as f64/gb,t as f64/gb))
        }})
    }
}
pub fn machine_id(r: &Remote) -> String {
    let key = serde_json::to_vec(&(&r.ssh, r.port, &r.identity, &r.wsl, &r.docker))
        .expect("plain remote fields");
    use std::fmt::Write;
    Sha256::digest(key)[..12]
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}
pub fn transport(r: &Remote) -> &'static str {
    if r.docker.is_some() {
        "docker"
    } else if r.wsl.is_some() {
        "wsl"
    } else {
        "ssh"
    }
}
pub fn targets(cfg: &Config) -> BTreeMap<String, Remote> {
    cfg.spaces
        .iter()
        .flat_map(|s| &s.panes)
        .filter_map(|p| p.remote.as_ref())
        .map(|r| (machine_id(r), r.clone()))
        .collect()
}
pub fn enabled(home: &Path, id: &str) -> bool {
    id == "@local"
        || (id.len() == 24
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && home
                .join("telemetry")
                .join(format!("{id}.enabled"))
                .is_file())
}
pub fn configure(home: &Path, cfg: &Config, id: &str, on: bool) -> Result<()> {
    ensure!(targets(cfg).contains_key(id), "unknown remote target");
    let dir = home.join("telemetry");
    std::fs::create_dir_all(&dir)?;
    let flag = dir.join(format!("{id}.enabled"));
    if on {
        std::fs::write(flag, b"1")?;
    } else if flag.exists() {
        std::fs::remove_file(flag)?;
    }
    Ok(())
}
fn parse(line: &str) -> Result<Sample> {
    let fields: Vec<_> = line.split_whitespace().collect();
    ensure!(
        fields.len() == 6 && fields[0] == "deck-v1",
        "invalid response"
    );
    let cpu: f32 = fields[1].parse()?;
    ensure!(cpu.is_finite() && (cpu == -1. || cpu >= 0.), "invalid cpu");
    let used: u64 = fields[2].parse()?;
    let total: u64 = fields[3].parse()?;
    let free: u64 = fields[4].parse()?;
    let disk: u64 = fields[5].parse()?;
    ensure!(free <= disk && used <= total, "inconsistent metrics");
    Ok(Sample {
        at: now(),
        cpu: (cpu >= 0.).then_some(cpu.min(100.)),
        memory_total: (total > 0).then_some(total),
        memory_used: (total > 0).then_some(used),
        disk_available: (disk > 0).then_some(free),
        disk_total: (disk > 0).then_some(disk),
    })
}
pub fn local() -> Result<Sample> {
    let mut sys = sysinfo::System::new()?;
    sys.refresh_cpu_usage();
    let disks = sysinfo::Disks::new_with_refreshed_list()?;
    let drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "/".into())
        .to_lowercase();
    let disk = disks.iter().find(|d| {
        d.mount_point()
            .to_string_lossy()
            .to_lowercase()
            .trim_end_matches('\\')
            == drive
    });
    std::thread::sleep(Duration::from_millis(1000));
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    let total = sys.total_memory();
    Ok(Sample {
        at: now(),
        cpu: Some(sys.global_cpu_usage()),
        memory_total: (total > 0).then_some(total),
        memory_used: (total > 0).then(|| sys.used_memory()),
        disk_available: disk
            .filter(|d| d.total_space() > 0)
            .map(|d| d.available_space().min(d.total_space())),
        disk_total: disk.map(|d| d.total_space()).filter(|n| *n > 0),
    })
}
pub fn collect(r: &Remote, cancelled: &std::sync::atomic::AtomicBool) -> Result<Sample> {
    let mut cmd = if let Some(container) = &r.docker {
        ensure!(
            !container.is_empty() && !container.starts_with('-'),
            "invalid container"
        );
        let mut c = Command::new("docker");
        c.args(["exec", "-i", container, "sh", "-s", "--", "docker"]);
        c
    } else if let Some(distro) = &r.wsl {
        // wsl.exe -d starts a distro that is shut down (and keeps it up): only probe a running one
        ensure!(wsl_running(distro)?, "distro not running");
        let mut c = Command::new("wsl.exe");
        if !distro.is_empty() {
            c.args(["-d", distro]);
        }
        c.args(["--exec", "sh", "-s", "--", "linux"]);
        c
    } else {
        let host = r.ssh.as_deref().context("missing host")?;
        ensure!(
            !host.is_empty() && !host.starts_with('-') && !host.contains(char::is_whitespace),
            "invalid destination"
        );
        let mut c = Command::new("ssh");
        c.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=5",
            "-o",
            "ClearAllForwardings=yes",
        ]);
        if let Some(port) = r.port {
            c.arg("-p").arg(port.to_string());
        }
        if let Some(identity) = &r.identity {
            c.arg("-i").arg(crate::util::expand(identity));
        }
        c.args([host, "sh -s -- linux"]);
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    let result = (|| {
        child
            .stdin
            .take()
            .context("stdin")?
            .write_all(include_str!("telemetry.sh").replace('\r', "").as_bytes())?;
        loop {
            ensure!(
                !cancelled.load(std::sync::atomic::Ordering::Relaxed),
                "cancelled"
            );
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "collector failed");
                break;
            }
            ensure!(start.elapsed() < Duration::from_secs(10), "timeout");
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut line = String::new();
        child
            .stdout
            .take()
            .context("stdout")?
            .take(1024)
            .read_to_string(&mut line)?;
        parse(&line)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
fn wsl_list(args: &[&str]) -> Result<String> {
    let mut c = Command::new("wsl.exe");
    c.args(args).env("WSL_UTF8", "1").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    let out = c.output()?;
    // older wsl.exe ignores WSL_UTF8 and writes UTF-16: dropping the NULs reads ASCII names
    Ok(String::from_utf8_lossy(&out.stdout).replace('\0', ""))
}
fn wsl_running(distro: &str) -> Result<bool> {
    let all = if distro.is_empty() {
        wsl_list(&["--list", "--verbose"])?
    } else {
        String::new()
    };
    Ok(distro_running(
        &all,
        &wsl_list(&["--list", "--running", "--quiet"])?,
        distro,
    ))
}
/// `verbose` is `wsl --list --verbose` (the default distro has a `*`), needed only when
/// `distro` is empty; `running` is `wsl --list --running --quiet`.
fn distro_running(verbose: &str, running: &str, distro: &str) -> bool {
    let name = if distro.is_empty() {
        let Some(name) = verbose
            .lines()
            .find_map(|l| l.trim().strip_prefix('*'))
            .and_then(|l| l.split_whitespace().next())
        else {
            return false;
        };
        name
    } else {
        distro
    };
    running.lines().any(|l| l.trim().eq_ignore_ascii_case(name))
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Entry {
    pub sample: Option<Sample>,
    pub failed: bool,
}
pub type Snapshot = BTreeMap<String, Entry>;
pub fn publish(home: &Path, data: &Snapshot) -> Result<()> {
    let dir = home.join("telemetry");
    std::fs::create_dir_all(&dir)?;
    crate::store::write_atomic(&dir.join("samples.json"), &serde_json::to_string(data)?)
}
pub fn report(home: &Path, cfg: &Config) -> Value {
    let data: Snapshot = std::fs::read(home.join("telemetry/samples.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut result = Vec::new();
    for (id, kind) in std::iter::once(("@local".into(), "local")).chain(
        targets(cfg)
            .iter()
            .map(|(id, r)| (id.clone(), transport(r))),
    ) {
        let on = enabled(home, &id);
        let entry = data.get(&id).filter(|_| on);
        let sample = entry.and_then(|v| v.sample.as_ref());
        result.push(json!({"id":id,"transport":kind,"enabled":on,"sample":sample,"age_seconds":sample.map(|s| now().saturating_sub(s.at)),"failed":entry.is_some_and(|e|e.failed),"stale":sample.is_none_or(|v|v.stale(now()))}));
    }
    json!({"interval_seconds":INTERVAL,"machines":result})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_expiry() {
        let s = parse("deck-v1 25 50 200 30 100").unwrap();
        assert_eq!(s.nightglass()["data"]["memPct"], 25.);
        assert_eq!(s.nightglass()["data"]["diskPct"], 70.);
        assert!(!s.stale(s.at + 9));
        assert!(s.stale(s.at + 10));
        assert!(parse("deck-v1 nan 1 2 3 4").is_err());
        assert!(parse("deck-v1 5 1 2 4 3").is_err());
        assert!(parse("deck-v1 -1 0 0 0 0").unwrap().nightglass()["data"]["cpu"].is_null());
    }
    #[test]
    fn a_shut_down_distro_is_not_probed() {
        let verbose =
            "  NAME      STATE     VERSION\n* Ubuntu    Stopped   2\n  Debian    Running   2\n";
        assert!(distro_running("", "Debian\n", "debian"));
        assert!(!distro_running("", "Debian\n", "Ubuntu"));
        assert!(!distro_running(verbose, "Debian\n", ""));
        assert!(distro_running(verbose, "Ubuntu\r\nDebian\r\n", ""));
        assert!(!distro_running("", "", "Ubuntu"));
    }
    #[test]
    fn target_identity() {
        let mut r = Remote {
            ssh: Some("example".into()),
            ..Default::default()
        };
        let id = machine_id(&r);
        r.dir = Some("other".into());
        assert_eq!(machine_id(&r), id);
        r.port = Some(2222);
        assert_ne!(machine_id(&r), id);
    }
}
