//! HTTPS for the phone page through Tailscale.
//!
//! Tailscale can give each PC a real certificate for its Tailscale name
//! (`<pc>.<tailnet>.ts.net`), once **HTTPS Certificates** is on in the tailnet's admin console
//! (DNS page). AgentDeck asks for it with `tailscale cert`, keeps it in `state/` and serves the
//! page with it on the Tailscale address, on the same port as plain HTTP: a connection that
//! starts with a TLS handshake gets HTTPS, anything else the plain page as before, so a Home
//! Screen icon added from the old address keeps working.
//!
//! With HTTPS the phone shows no "Not Secure" label, offers a real install, and the page can
//! start with no connection at all (a service worker keeps it).
//!
//! What happened last is in `state/phone-https.json`, for the settings window.

use anyhow::{bail, Context, Result};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the settings window shows about HTTPS.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// The PC's Tailscale name, when Tailscale is up ("pc.example.ts.net").
    #[serde(default)]
    pub name: String,
    /// HTTPS is served with a certificate for `name`.
    #[serde(default)]
    pub on: bool,
    /// Why not, in plain words, when it isn't.
    #[serde(default)]
    pub why: String,
}

/// The certificate in use: the name it is for and the server settings made from it.
#[derive(Clone)]
pub struct Tls {
    pub name: String,
    pub config: Arc<rustls::ServerConfig>,
}

fn cert_path(home: &Path) -> PathBuf {
    home.join("state").join("phone-cert.pem")
}
fn key_path(home: &Path) -> PathBuf {
    home.join("state").join("phone-key.pem")
}
fn status_path(home: &Path) -> PathBuf {
    home.join("state").join("phone-https.json")
}

/// What happened last (for the settings window).
pub fn status(home: &Path) -> Status {
    std::fs::read_to_string(status_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_status(home: &Path, s: &Status) {
    if let Ok(t) = serde_json::to_string(s) {
        let _ = std::fs::create_dir_all(home.join("state"));
        let _ = std::fs::write(status_path(home), t);
    }
}

/// The `tailscale` program: on PATH, else where its installer puts it.
fn tailscale_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let installed = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
            .join("Tailscale")
            .join("tailscale.exe");
        if installed.is_file() {
            return Some(installed);
        }
    }
    let name = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join(name))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
        .find(|p| p.is_file())
}

fn command(exe: &Path) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW); // no console window
    }
    c
}

/// This PC's Tailscale name and whether the tailnet hands out certificates for it, from
/// `tailscale status --json`.
pub fn name_and_https(status_json: &str) -> Option<(String, bool)> {
    let v: serde_json::Value = serde_json::from_str(status_json).ok()?;
    if v["BackendState"].as_str() != Some("Running") {
        return None;
    }
    let name = v["Self"]["DNSName"]
        .as_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    let https = v["CertDomains"].as_array().is_some_and(|d| {
        d.iter()
            .any(|x| x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(&name)))
    });
    Some((name, https))
}

/// Ask Tailscale for the certificate (it renews it when it is close to expiring, else hands
/// back the one it has) and load it. Writes what happened to the status file.
pub fn refresh(home: &Path) -> Option<Tls> {
    let mut st = Status::default();
    let out = (|| -> Result<Tls> {
        let exe = tailscale_exe().context("Tailscale isn't installed on this PC")?;
        let o = command(&exe)
            .args(["status", "--json"])
            .output()
            .context("couldn't ask Tailscale")?;
        let Some((name, https)) = name_and_https(&String::from_utf8_lossy(&o.stdout)) else {
            bail!("Tailscale isn't running or signed in on this PC");
        };
        st.name = name.clone();
        if !https {
            bail!(
                "HTTPS certificates are off for your tailnet: turn on \"HTTPS Certificates\" on the DNS page of the Tailscale admin console"
            );
        }
        std::fs::create_dir_all(home.join("state"))?;
        let (cert, key) = (cert_path(home), key_path(home));
        let o = command(&exe)
            .arg("cert")
            .arg("--cert-file")
            .arg(&cert)
            .arg("--key-file")
            .arg(&key)
            .arg(&name)
            .output()
            .context("couldn't run tailscale cert")?;
        if !o.status.success() {
            let msg = String::from_utf8_lossy(&o.stderr);
            bail!("Tailscale didn't give a certificate: {}", msg.trim());
        }
        let config = load(&cert, &key)?;
        Ok(Tls { name, config })
    })();
    match out {
        Ok(t) => {
            st.on = true;
            save_status(home, &st);
            Some(t)
        }
        Err(e) => {
            st.why = format!("{e:#}");
            save_status(home, &st);
            None
        }
    }
}

/// Server settings from a certificate file and its key (PEM).
pub fn load(cert: &Path, key: &Path) -> Result<Arc<rustls::ServerConfig>> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert)
        .context("reading the certificate")?
        .collect::<std::result::Result<_, _>>()
        .context("reading the certificate")?;
    if certs.is_empty() {
        bail!("the certificate file is empty");
    }
    let key = PrivateKeyDer::from_pem_file(key).context("reading the certificate's key")?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("the certificate and its key don't match")?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

// ---------------------------------------------------------------- the public address (Funnel)

/// What the settings window shows about the public address.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FunnelStatus {
    /// Funnel serves the page at `url` now.
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub url: String,
    /// Why not, in plain words, when it isn't.
    #[serde(default)]
    pub why: String,
    /// A link Tailscale gave to allow Funnel for this PC, when it asked for one.
    #[serde(default)]
    pub enable_link: String,
    /// When it turns itself off (seconds since 1970), if it does.
    #[serde(default)]
    pub until: u64,
}

fn funnel_path(home: &Path) -> PathBuf {
    home.join("state").join("phone-funnel.json")
}

pub fn funnel_status(home: &Path) -> FunnelStatus {
    std::fs::read_to_string(funnel_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_funnel_status(home: &Path, s: &FunnelStatus) {
    if let Ok(t) = serde_json::to_string(s) {
        let _ = std::fs::create_dir_all(home.join("state"));
        let _ = std::fs::write(funnel_path(home), t);
    }
}

/// The first `https://login.tailscale.com/...` link in Tailscale's output (it prints one when
/// Funnel isn't allowed for this PC yet).
pub fn link_in(text: &str) -> Option<String> {
    let at = text.find("https://login.tailscale.com/")?;
    Some(
        text[at..]
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ',', ')'])
            .to_string(),
    )
}

/// Run `tailscale` with `args`, giving up after `limit` (Funnel can sit waiting for it to be
/// allowed in the browser). Returns (finished ok, everything it printed).
fn run_limited(args: &[&str], limit: std::time::Duration) -> Result<(bool, String)> {
    use std::io::Read;
    let exe = tailscale_exe().context("Tailscale isn't installed on this PC")?;
    let mut child = command(&exe)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("couldn't run tailscale")?;
    let started = std::time::Instant::now();
    let ok = loop {
        if let Some(st) = child.try_wait()? {
            break st.success();
        }
        if started.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut out);
    }
    Ok((ok, out))
}

/// Tailscale Funnel publishing the page, run in the foreground as a child of this process:
/// Tailscale stops publishing the moment it ends, and it ends with this process (a Windows job
/// kills it even if AgentDeck crashes), so the address is never left pointing at a port some
/// other program could take while AgentDeck isn't running.
pub struct Funnel {
    child: std::process::Child,
}

impl Funnel {
    /// Still publishing.
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Publish `http://127.0.0.1:<local_port>` at `https://<name>`. Err: why not, and the link
/// Tailscale gave to allow Funnel for this PC, if it gave one.
pub fn funnel_start(name: &str, local_port: u16) -> std::result::Result<Funnel, (String, String)> {
    use std::io::Read;
    let fail = |why: String| (why, String::new());
    let exe = tailscale_exe().ok_or_else(|| fail("Tailscale isn't installed on this PC".into()))?;
    let target = format!("http://127.0.0.1:{local_port}");
    let mut child = command(&exe)
        .args(["funnel", "--yes", &target])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| fail(format!("couldn't run tailscale: {e}")))?;
    kill_with_this_process(&child);
    // what it prints, gathered as it comes (it keeps running, so it is never read to the end)
    let said = Arc::new(std::sync::Mutex::new(String::new()));
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let said = said.clone();
        std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 1024];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut s) = said.lock() {
                    if s.len() < 16 * 1024 {
                        s.push_str(&String::from_utf8_lossy(&buf[..n]));
                    }
                }
            }
        });
    }
    let started = std::time::Instant::now();
    loop {
        let out = said.lock().map(|s| s.clone()).unwrap_or_default();
        if out.contains("Available on the internet") {
            let _ = name;
            return Ok(Funnel { child });
        }
        if let Ok(Some(_)) = child.try_wait() {
            std::thread::sleep(std::time::Duration::from_millis(200)); // the last words
            let out = said.lock().map(|s| s.clone()).unwrap_or_default();
            return Err(why_not(&out));
        }
        if started.elapsed() >= std::time::Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            let out = said.lock().map(|s| s.clone()).unwrap_or_default();
            return Err(why_not(&out));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Why Funnel didn't start, from what Tailscale printed, and its link to allow it if any.
fn why_not(out: &str) -> (String, String) {
    let link = link_in(out).unwrap_or_default();
    if !link.is_empty() {
        return (
            "Funnel isn't allowed for this PC yet: open the link to allow it".into(),
            link,
        );
    }
    let o = out.trim();
    (
        format!(
            "Tailscale didn't turn Funnel on: {}",
            if o.is_empty() { "no answer" } else { o }
        ),
        String::new(),
    )
}

/// A Funnel an older AgentDeck left on in the background (`--bg`) for this port: taken down.
pub fn funnel_cleanup(local_port: u16) {
    if let Ok((_, out)) = run_limited(&["funnel", "status"], std::time::Duration::from_secs(10)) {
        if out.contains(&format!("127.0.0.1:{local_port}")) {
            let _ = run_limited(
                &["funnel", "--yes", "--https=443", "off"],
                std::time::Duration::from_secs(15),
            );
        }
    }
}

/// Make Windows end `child` when this process ends, however it ends.
#[cfg(windows)]
fn kill_with_this_process(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time: i64,
        per_job_user_time: i64,
        limit_flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct IoCounters([u64; 6]);
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attrs: *mut std::ffi::c_void, name: *const u16) -> isize;
        fn SetInformationJobObject(
            job: isize,
            class: i32,
            info: *mut std::ffi::c_void,
            len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
    }
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    // one job for the life of this process; Windows closes it (killing what is in it) at exit
    static JOB: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    let job = *JOB.get_or_init(|| {
        // SAFETY: plain Win32 calls with a zeroed, correctly sized struct.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job != 0 {
                let mut info = ExtendedLimits::default();
                info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    EXTENDED_LIMIT_INFORMATION,
                    &mut info as *mut _ as *mut std::ffi::c_void,
                    std::mem::size_of::<ExtendedLimits>() as u32,
                );
            }
            job
        }
    });
    if job != 0 {
        // SAFETY: the child's handle is valid while `child` lives.
        unsafe {
            AssignProcessToJobObject(job, child.as_raw_handle() as isize);
        }
    }
}

#[cfg(not(windows))]
fn kill_with_this_process(_child: &std::process::Child) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tailscale_status() {
        let on = r#"{"BackendState":"Running","Self":{"DNSName":"My-PC.tail1234.ts.net."},"CertDomains":["my-pc.tail1234.ts.net"]}"#;
        assert_eq!(
            name_and_https(on),
            Some(("my-pc.tail1234.ts.net".to_string(), true))
        );
        let off = r#"{"BackendState":"Running","Self":{"DNSName":"my-pc.tail1234.ts.net."},"CertDomains":null}"#;
        assert_eq!(
            name_and_https(off),
            Some(("my-pc.tail1234.ts.net".to_string(), false))
        );
        let stopped = r#"{"BackendState":"Stopped","Self":{"DNSName":"my-pc.tail1234.ts.net."}}"#;
        assert_eq!(name_and_https(stopped), None);
        assert_eq!(name_and_https("not json"), None);
    }

    #[test]
    fn finds_the_link_to_allow_funnel() {
        let out = "Funnel is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/funnel?node=abc123.\n";
        assert_eq!(
            link_in(out).as_deref(),
            Some("https://login.tailscale.com/f/funnel?node=abc123")
        );
        assert_eq!(link_in("all good"), None);
    }
}
