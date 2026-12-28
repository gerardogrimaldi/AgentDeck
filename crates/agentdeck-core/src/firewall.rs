//! Windows Firewall and the phone page: whether this program may take connections on the
//! networks the page listens on.
//!
//! The first time a program listens, Windows asks once, with a box for private and one for public
//! networks, and blocks the one left unticked. Tailscale counts as a private network, a home
//! Wi-Fi often as public, so a phone can be shut out of one of them without anything saying so.
//! Settings → Phone shows what is blocked and offers to allow it (an administrator prompt).

use std::net::IpAddr;
use std::path::Path;

/// A network the page listens on that the firewall blocks this program on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    /// "Tailscale" or "Wi-Fi".
    pub network: String,
    /// The kind Windows gives that network: "Private", "Public" or "Domain".
    pub profile: String,
}

#[cfg(windows)]
fn powershell(script: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Which of `addrs` (the page's addresses) Windows Firewall blocks `program` on. Takes a second
/// or two (it asks PowerShell): call it off the window's thread.
#[cfg(windows)]
pub fn check(program: &Path, addrs: &[IpAddr]) -> Vec<Blocked> {
    if addrs.is_empty() {
        return Vec::new();
    }
    let prog = program.to_string_lossy().replace('\'', "''");
    let ips: Vec<String> = addrs.iter().map(|a| format!("'{a}'")).collect();
    // for each address: the network kind of its interface; and this program's inbound rules
    // (a rule may name it with variables, like %USERPROFILE%: compared once they're filled in)
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue'; \
         $nets = foreach ($ip in @({ips})) {{ $a = (Get-NetIPAddress -IPAddress $ip).InterfaceAlias; \
           $p = (Get-NetConnectionProfile -InterfaceAlias $a).NetworkCategory; [pscustomobject]@{{ip=$ip; profile=\"$p\"}} }}; \
         $rules = Get-NetFirewallApplicationFilter | Where-Object {{ [Environment]::ExpandEnvironmentVariables($_.Program) -eq '{prog}' }} | Get-NetFirewallRule | \
           Where-Object {{ $_.Enabled -eq 'True' -and $_.Direction -eq 'Inbound' }} | \
           ForEach-Object {{ [pscustomobject]@{{action=\"$($_.Action)\"; profile=\"$($_.Profile)\"}} }}; \
         [pscustomobject]@{{nets=@($nets); rules=@($rules)}} | ConvertTo-Json -Depth 4 -Compress",
        ips = ips.join(",")
    );
    let Some(out) = powershell(&script) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(out.trim()) else {
        return Vec::new();
    };
    let as_list = |x: &serde_json::Value| -> Vec<serde_json::Value> {
        match x {
            serde_json::Value::Array(a) => a.clone(),
            serde_json::Value::Null => Vec::new(),
            other => vec![other.clone()],
        }
    };
    let rules = as_list(&v["rules"]);
    let covers = |profiles: &str, p: &str| {
        profiles == "Any"
            || profiles
                .split(',')
                .any(|x| x.trim().eq_ignore_ascii_case(p))
    };
    let mut out = Vec::new();
    for n in as_list(&v["nets"]) {
        let profile = n["profile"].as_str().unwrap_or("").to_string();
        let ip: IpAddr = match n["ip"].as_str().and_then(|s| s.parse().ok()) {
            Some(ip) => ip,
            None => continue,
        };
        if profile.is_empty() {
            continue;
        }
        let action_for = |action: &str| {
            rules.iter().any(|r| {
                r["action"].as_str() == Some(action)
                    && covers(r["profile"].as_str().unwrap_or(""), &profile)
            })
        };
        // a block rule wins; no rule at all: Windows blocks it too (and would ask)
        let blocked = action_for("Block") || !action_for("Allow");
        // a program with no rules at all hasn't been asked about yet: Windows asks on first use
        if blocked && !rules.is_empty() {
            out.push(Blocked {
                network: if crate::phone::is_tailscale_ip(ip) {
                    "Tailscale".into()
                } else {
                    "Wi-Fi".into()
                },
                profile,
            });
        }
    }
    out
}

#[cfg(not(windows))]
pub fn check(_program: &Path, _addrs: &[IpAddr]) -> Vec<Blocked> {
    Vec::new()
}

/// Allow `program` on `profiles` ("Private", "Public"): its block rules for them become allow,
/// and an allow rule is added where it has none. Windows asks for an administrator first.
/// Returns whether it ran (not whether the person said yes: check again after).
#[cfg(windows)]
pub fn allow(program: &Path, profiles: &[String]) -> bool {
    let prog = program.to_string_lossy().replace('\'', "''");
    let list: Vec<String> = profiles
        .iter()
        .filter(|p| ["Private", "Public", "Domain"].contains(&p.as_str()))
        .map(|p| format!("'{p}'"))
        .collect();
    if list.is_empty() {
        return false;
    }
    let inner = format!(
        "$prog='{prog}'; foreach ($p in @({list})) {{ \
           $r = Get-NetFirewallApplicationFilter | Where-Object {{ [Environment]::ExpandEnvironmentVariables($_.Program) -eq $prog }} | Get-NetFirewallRule | Where-Object {{ $_.Direction -eq 'Inbound' }}; \
           $r | Where-Object {{ $_.Action -eq 'Block' -and ($_.Profile -match $p -or $_.Profile -eq 'Any') }} | Set-NetFirewallRule -Action Allow; \
           if (-not ($r | Where-Object {{ $_.Action -eq 'Allow' -and ($_.Profile -match $p -or $_.Profile -eq 'Any') }})) {{ \
             New-NetFirewallRule -DisplayName 'AgentDeck (phone page)' -Direction Inbound -Program $prog -Action Allow -Profile $p | Out-Null }} }}",
        list = list.join(",")
    );
    // run it elevated (Windows shows its administrator prompt), the script handed over encoded
    // (UTF-16, base64): a script in quotes would have its `$` names filled in by this PowerShell
    // before the elevated one sees it
    let utf16: Vec<u8> = inner.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let outer = format!(
        "Start-Process powershell -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-EncodedCommand','{}'",
        crate::push::b64_std(&utf16)
    );
    powershell(&outer).is_some()
}

#[cfg(not(windows))]
pub fn allow(_program: &Path, _profiles: &[String]) -> bool {
    false
}
