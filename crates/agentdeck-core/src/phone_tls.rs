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
        c.creation_flags(0x0800_0000); // no console window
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
}
