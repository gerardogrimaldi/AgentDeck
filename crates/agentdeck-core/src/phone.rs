//! The phone page: a small web server, run by the background console host, so a phone can
//! watch the consoles and answer them. Nothing here is on until `settings.phone.enabled`.
//!
//! **Who may use it.** A phone pairs once: the window (or `agentdeck phone pair`) makes a
//! one-time code, shown as a QR code that holds `http://<address>:<port>/#pair=<code>`. The
//! page trades the code (valid five minutes, once) for a long random token and keeps it. Every
//! later request carries the token as `Authorization: Bearer …`. Only a hash of each token is
//! stored (`state/phones.json`), so a phone can be revoked and a copied file gives nothing.
//!
//! **Where it listens.** Only on the addresses chosen in the settings (this PC's Tailscale
//! address and/or its local-network address), never on every interface. The Tailscale
//! address is encrypted by Tailscale; the local network address is plain HTTP.
//!
//! The request handling ([`handle`]) is a plain function over [`Consoles`], so it is tested
//! without sockets.

use crate::console::Listed;
use crate::model::{Phone, PhoneNetwork};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The page a phone opens.
pub const PAGE: &str = include_str!("phone.html");

/// The icon for the phone's Home Screen: AgentDeck's, at 80 % on a dark square (a phone
/// fills transparent corners with black, and rounds the square itself).
const ICON_180: &[u8] = include_bytes!("../../../assets/phone-icon-180.png");
const ICON_192: &[u8] = include_bytes!("../../../assets/phone-icon-192.png");
const ICON_512: &[u8] = include_bytes!("../../../assets/phone-icon-512.png");

/// The page's service worker (HTTPS only): the page and its icons come from the network when
/// it answers within a few seconds, else from the copy kept the last time. Nothing of the API
/// is ever kept.
const SERVICE_WORKER: &str = r##"var CACHE = "agentdeck-page";
function offline() {
  return new Response('<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">' +
    '<body style="margin:0;background:#0f1117;color:#e8eaf2;font:16px -apple-system,system-ui,sans-serif;display:flex;align-items:center;justify-content:center;height:100vh;text-align:center;padding:24px;box-sizing:border-box">' +
    '<div><h2 style="margin:0 0 10px">Can\u2019t reach your PC</h2><p style="color:#8b91a7;margin:0 0 18px">Turn on Tailscale on this phone (or go back to the Wi-Fi at home), and check AgentDeck is running on the PC.</p>' +
    '<button onclick="location.reload()" style="font:inherit;padding:10px 18px;border:0;border-radius:10px;background:#8b7cf6;color:#0f1117">Try again</button></div>',
    { headers: { "Content-Type": "text/html; charset=utf-8" } });
}
self.addEventListener("install", function () { self.skipWaiting(); });
self.addEventListener("activate", function (e) { e.waitUntil(self.clients.claim()); });
self.addEventListener("fetch", function (e) {
  var r = e.request, u = new URL(r.url);
  if (r.method !== "GET" || u.origin !== location.origin || u.pathname.indexOf("/api/") === 0) return;
  var key = r.mode === "navigate" ? "/" : u.pathname;
  e.respondWith(new Promise(function (done) {
    var settled = false;
    function fromCache() {
      caches.open(CACHE).then(function (c) { return c.match(key); }).then(function (m) {
        if (settled) return;
        settled = true;
        // nothing kept yet: say so instead of a blank page
        done(m || (r.mode === "navigate" ? offline() : Response.error()));
      });
    }
    var slow = setTimeout(fromCache, 4000);
    fetch(r).then(function (resp) {
      clearTimeout(slow);
      if (resp.ok) { var copy = resp.clone(); caches.open(CACHE).then(function (c) { c.put(key, copy); }); }
      if (!settled) { settled = true; done(resp); }
    }, function () { clearTimeout(slow); fromCache(); });
  }));
});
// a notification from the PC (see `crate::push`): shown as is; tapping it opens its console
self.addEventListener("push", function (e) {
  var m = {};
  try { m = e.data ? e.data.json() : {}; } catch (x) {}
  e.waitUntil(self.registration.showNotification(m.title || "AgentDeck", {
    // one per console (a newer one replaces it); others (the test) each their own
    body: m.body || "", tag: m.target || ("agentdeck-" + Date.now()), data: { target: m.target || "" }, icon: "/icon-192.png"
  }));
});
self.addEventListener("notificationclick", function (e) {
  e.notification.close();
  var t = (e.notification.data || {}).target || "";
  var url = "/" + (t ? "#open=" + encodeURIComponent(t) : "");
  // noted first where the page finds it however it comes up (an iPhone restarts a Home Screen
  // page on a tap, losing any message or address)
  var note = caches.open("agentdeck-open").then(function (c) {
    return c.put("/__open", new Response(JSON.stringify({ target: t, at: Date.now() })));
  }).catch(function () {});
  e.waitUntil(note.then(function () { return self.clients.matchAll({ type: "window", includeUncontrolled: true }); }).then(function (list) {
    // the page is open (in the background): tell it which console, and bring it up
    if (list.length) {
      list[0].postMessage({ open: t });
      return list[0].focus ? list[0].focus() : null;
    }
    return self.clients.openWindow(url);
  }));
});
"##;

/// The page's version as the phone sees it: a fingerprint of the page itself, so a phone that
/// kept an older copy renews it whenever the page changed.
fn page_version() -> String {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        // not AgentDeck's own version: the public address would tell anyone which one runs here
        let h = sha(&format!("{PAGE}{SERVICE_WORKER}"));
        format!("p{}", &h[..12])
    })
    .clone()
}

/// What lets a phone add the page to its Home Screen and open it like an app.
fn manifest() -> serde_json::Value {
    serde_json::json!({
        "name": "AgentDeck",
        "short_name": "AgentDeck",
        "description": "Watch and answer your AgentDeck consoles.",
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "background_color": "#0f1117",
        "theme_color": "#0f1117",
        "icons": [
            { "src": "/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any maskable" },
            { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any maskable" }
        ]
    })
}

/// How long a pairing code works.
const PAIR_SECS: u64 = 300;
/// Wrong pairing codes tried before the code is thrown away.
const PAIR_TRIES: u32 = 5;
/// Failed requests from one address before it is turned away for a while.
const FAILS: u32 = 10;
const FAIL_WINDOW: Duration = Duration::from_secs(600);
/// Over the public address the failures are counted per caller (the address Tailscale says the
/// request came from): this many an hour each...
const PUBLIC_FAILS: u32 = 5;
const PUBLIC_WINDOW: Duration = Duration::from_secs(3600);
/// ...and all callers together, this many an hour, a ceiling for callers that hide or fake their
/// address (a program on this PC can say any address).
const PUBLIC_FAILS_ALL: u32 = 60;
/// The key all the public address's failures are counted under too.
const PUBLIC_KEY: IpAddr = IpAddr::V4(Ipv4Addr::new(0, 0, 0, 1));
/// A phone that hasn't been used for this long can't use the public address until it has been
/// used at home or over Tailscale again.
const PUBLIC_IDLE: u64 = 14 * 24 * 3600;
/// Connections served at once; more are dropped (a phone needs one or two).
const MAX_CONNS: usize = 32;
/// A live stream of a console (`/api/stream`): the response's type, and how long one lasts
/// before the page opens the next (so one that went stale doesn't stay forever).
const STREAM: &str = "application/x-ndjson";
const STREAM_MAX: Duration = Duration::from_secs(300);

// ---------------------------------------------------------------- tokens and pairing
/// Pairing and the paired-phones file are read, changed and written as one step: two phones (or one
/// page that asks twice) must not both pass the check and then overwrite each other's entry.
static STORE: Mutex<()> = Mutex::new(());

/// The phones' files may be changed by this process and another (the host's page updates when
/// a phone was last seen; the window or the CLI revokes): one at a time across processes too,
/// or a revoke could be written over with the list read just before it.
struct StoreLock {
    _inner: std::sync::MutexGuard<'static, ()>,
    file: Option<PathBuf>,
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        if let Some(f) = &self.file {
            let _ = std::fs::remove_file(f);
        }
    }
}

fn locked(home: &Path) -> StoreLock {
    let inner = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let path = home.join("state").join("phones.lock");
    let _ = std::fs::create_dir_all(home.join("state"));
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => {
                return StoreLock {
                    _inner: inner,
                    file: Some(path),
                }
            }
            Err(_) => {
                // left by a process that ended mid-way (they hold it for milliseconds)
                let stale = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > Duration::from_secs(10));
                if stale {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                if Instant::now() > until {
                    // better on than stuck: the in-process lock still holds
                    return StoreLock {
                        _inner: inner,
                        file: None,
                    };
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// A paired phone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Paired {
    pub id: String,
    pub name: String,
    /// SHA-256 of its token (hex).
    pub hash: String,
    pub created: u64,
    pub last_seen: u64,
    /// The phone it was carried over from with a transfer code (a Home Screen copy, the page at
    /// another address): it goes when that one is revoked, and keeps its age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Pairing {
    hash: String,
    /// SHA-256 of the 6-digit code (for typing it where a QR code can't be scanned).
    #[serde(default)]
    short_hash: String,
    expires: u64,
}

/// A new pairing: the long code (it goes in the QR code) and a 6-digit one to type.
pub struct NewPairing {
    pub code: String,
    /// Digits only, like "482913" (shown as "482 913").
    pub short: String,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn sha(s: &str) -> String {
    hex(&Sha256::digest(s.as_bytes()))
}

/// `n` random bytes from the OS, as hex.
fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("the OS has no random numbers");
    hex(&b)
}

/// Equal without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    crate::util::same_secret(a, b)
}

fn phones_path(home: &Path) -> PathBuf {
    home.join("state").join("phones.json")
}

/// Whether what listens at `addr` is this PC's phone page (its "are you there?" gives `id`).
fn answers_as(addr: SocketAddr, id: &str) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_secs(2)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    if s.write_all(b"GET /api/ping HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut out = Vec::new();
    let _ = s.take(64 * 1024).read_to_end(&mut out);
    String::from_utf8_lossy(&out).contains(&format!("\"id\":\"{id}\""))
}

/// How soon to try Funnel again: every 30 s while Tailscale waits for it to be allowed (the
/// user has its link open), else every 5 minutes.
fn funnel_retry(home: &Path) -> Duration {
    if crate::phone_tls::funnel_status(home).enable_link.is_empty() {
        Duration::from_secs(300)
    } else {
        Duration::from_secs(30)
    }
}

fn public_since_path(home: &Path) -> PathBuf {
    home.join("state").join("phone-public-since")
}

/// When the public address was turned on (written the first time it is seen on).
fn public_since(home: &Path) -> u64 {
    let p = public_since_path(home);
    if let Some(t) = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| t.trim().parse().ok())
    {
        return t;
    }
    let t = now();
    let _ = write_atomic(&p, &t.to_string());
    t
}

/// When the public address turns itself off (0 = it doesn't).
fn public_until(home: &Path, hours: u32) -> u64 {
    if hours == 0 {
        0
    } else {
        public_since(home) + u64::from(hours) * 3600
    }
}

fn public_expired(home: &Path, hours: u32) -> bool {
    let until = public_until(home, hours);
    until != 0 && now() >= until
}

/// The caller of a request that came through Tailscale Funnel: the last address in
/// `X-Forwarded-For`, the one Tailscale added (the ones before it are whatever the caller sent).
fn forwarded_for(req: &Req) -> Option<IpAddr> {
    req.headers
        .get("x-forwarded-for")?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// The last phone that connected (`{"name", "via", "at"}`; via = lan | tailscale | public),
/// for the window's notification.
pub fn phone_seen_path(home: &Path) -> PathBuf {
    home.join("state").join("phone-seen.json")
}

fn pairing_path(home: &Path) -> PathBuf {
    home.join("state").join("pairing.json")
}

fn write_atomic(path: &Path, text: &str) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The phones that are paired.
pub fn list(home: &Path) -> Vec<Paired> {
    std::fs::read_to_string(phones_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(home: &Path, v: &[Paired]) -> Result<()> {
    write_atomic(&phones_path(home), &serde_json::to_string_pretty(v)?)
}

/// Stop a phone from getting in (by its id from [`list`]). Returns whether there was one.
pub fn revoke(home: &Path, id: &str) -> bool {
    let _g = locked(home);
    let mut v = list(home);
    let before = v.len();
    // and the logins carried over from it
    v.retain(|p| p.id != id && p.from.as_deref() != Some(id));
    let found = v.len() != before;
    if found {
        let _ = save(home, &v);
        // and the transfer codes it asked for (a code in an old URL mustn't bring it back)
        let left: Vec<Transfer> = read_transfers(home)
            .into_iter()
            .filter(|t| t.from.as_deref() != Some(id))
            .collect();
        let _ = write_transfers(home, &left);
        // and their push notifications
        let ids: Vec<String> = v.iter().map(|p| p.id.clone()).collect();
        crate::push::keep_only(home, &ids);
    }
    found
}

/// A one-time code for pairing a phone, good for five minutes. A new code replaces the old.
pub fn new_pairing_code(home: &Path) -> Result<String> {
    Ok(new_pairing(home)?.code)
}

/// A new pairing, with the 6-digit code as well. Either one pairs a phone, once, for five
/// minutes; the QR code is for a phone's camera, the digits for the Home Screen copy of the page
/// (which can't scan: a scan opens Safari). Five wrong tries throw the pairing away, so six
/// digits are enough.
pub fn new_pairing(home: &Path) -> Result<NewPairing> {
    let _g = locked(home);
    let code = random_hex(10);
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("the OS has no random numbers");
    let short = format!("{:06}", u32::from_le_bytes(b) % 1_000_000);
    let p = Pairing {
        hash: sha(&code),
        short_hash: sha(&short),
        expires: now() + PAIR_SECS,
    };
    write_atomic(&pairing_path(home), &serde_json::to_string(&p)?)?;
    Ok(NewPairing { code, short })
}

/// Trade a pairing code for a token (`None`: wrong, used or too old). The code is used up.
pub fn redeem(home: &Path, code: &str, name: &str) -> Option<String> {
    redeem_checked(home, code, name).ok()
}

/// [`redeem`], saying why it did not work.
/// Redeem a transfer code only (never a pairing code): what the public address accepts.
fn redeem_transfer(home: &Path, code: &str, name: &str) -> Option<String> {
    let _g = locked(home);
    let mut transfers = read_transfers(home);
    let i = transfers
        .iter()
        .position(|t| t.expires >= now() && same(&t.hash, &sha(code.trim())))?;
    let t = transfers.remove(i);
    let _ = write_transfers(home, &transfers);
    // only for a phone that is still paired
    t.from.as_ref()?;
    add_transferred(home, t.from.as_deref(), name).ok()
}

pub fn redeem_checked(
    home: &Path,
    code: &str,
    name: &str,
) -> std::result::Result<String, &'static str> {
    let _g = locked(home);
    let typed = code.trim();
    // a one-time transfer code (see [`new_transfer`]): a paired phone logging in its Home Screen copy
    let mut transfers = read_transfers(home);
    if let Some(i) = transfers.iter().position(|t| same(&t.hash, &sha(typed))) {
        let t = transfers.remove(i);
        let _ = write_transfers(home, &transfers);
        return add_transferred(home, t.from.as_deref(), name);
    }
    let p: Pairing = match std::fs::read_to_string(pairing_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
    {
        Some(p) => p,
        // nothing is waiting, unless a transfer is: then this was a guess at one
        None if transfers.is_empty() => return Err("no pairing code is waiting"),
        None => return Err("wrong pairing code"),
    };
    if p.expires < now() {
        return Err("the pairing code has run out");
    }
    // the long code as it is, or the 6 digits typed with spaces or a dash between them
    let digits: String = typed.chars().filter(|c| c.is_ascii_digit()).collect();
    let is_short = digits.len() == 6
        && typed
            .chars()
            .all(|c| c.is_ascii_digit() || c == ' ' || c == '-');
    let ok = same(&p.hash, &sha(typed))
        || (is_short && !p.short_hash.is_empty() && same(&p.short_hash, &sha(&digits)));
    if !ok {
        return Err("wrong pairing code");
    }
    let _ = std::fs::remove_file(pairing_path(home));
    add_phone(home, name)
}

/// A new paired phone: its token (returned) and its entry in the list.
/// A login carried over from phone `from` with a transfer code: it counts as that phone (its age,
/// so the public address's two weeks keep counting; revoking that phone revokes it too), and is
/// named after it, never just what the page asked for (no copying another phone's name).
fn add_transferred(
    home: &Path,
    from: Option<&str>,
    asked: &str,
) -> std::result::Result<String, &'static str> {
    let mut v = list(home);
    let parent = match from {
        Some(id) => match v.iter().find(|p| p.id == id) {
            Some(p) => p.clone(),
            // its phone was revoked: the code pairs nothing
            None => return Err("the phone this code came from isn't paired any more"),
        },
        None => return add_phone(home, asked),
    };
    let asked: String = asked.chars().filter(|c| !c.is_control()).take(40).collect();
    let mut name = if asked.trim().starts_with(&parent.name) {
        asked.trim().to_string()
    } else {
        format!("{} (copy)", parent.name)
    };
    let base = name.clone();
    let mut n = 2;
    while v.iter().any(|p| p.name == name) {
        name = format!("{base} {n}");
        n += 1;
    }
    let token = random_hex(32);
    v.push(Paired {
        id: random_hex(4),
        name,
        hash: sha(&token),
        created: parent.created,
        last_seen: parent.last_seen,
        from: Some(parent.from.clone().unwrap_or(parent.id.clone())),
    });
    save(home, &v).map_err(|_| "could not save the phone")?;
    Ok(token)
}

fn add_phone(home: &Path, name: &str) -> std::result::Result<String, &'static str> {
    let token = random_hex(32);
    let mut v = list(home);
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    v.push(Paired {
        id: random_hex(4),
        name: if name.trim().is_empty() {
            "Phone".into()
        } else {
            name.trim().into()
        },
        hash: sha(&token),
        created: now(),
        last_seen: now(),
        from: None,
    });
    save(home, &v).map_err(|_| "could not save the phone")?;
    Ok(token)
}

/// How long a transfer code works. The page keeps a fresh one in the address it is at, and an icon
/// added to the Home Screen keeps whichever it had then, so it must last until the icon is opened
/// (a minute or two after adding it, usually; not days).
const TRANSFER_SECS: u64 = 1800;

#[derive(Serialize, Deserialize)]
struct Transfer {
    hash: String,
    expires: u64,
    /// The phone that asked for it.
    #[serde(default)]
    from: Option<String>,
}

fn transfer_path(home: &Path) -> PathBuf {
    home.join("state").join("transfer.json")
}

/// The transfer codes still good (the old ones are dropped).
fn read_transfers(home: &Path) -> Vec<Transfer> {
    let mut v: Vec<Transfer> = std::fs::read_to_string(transfer_path(home))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    v.retain(|t| t.expires >= now());
    v
}

fn write_transfers(home: &Path, v: &[Transfer]) -> Result<()> {
    write_atomic(&transfer_path(home), &serde_json::to_string(v)?)
}

/// A code that works once, for half an hour, to log in a *second copy of the page* (the one put on
/// the Home Screen, which has its own storage) from a phone that is already paired. It goes in
/// the address that copy saves, in place of the phone's own login: what the icon keeps is a
/// used-up code, nothing that can be reused. The copy trades it for a login of its own (its own
/// entry in the list of phones, so it can be revoked on its own). Asking for one needs a login.
pub fn new_transfer(home: &Path, from: Option<&str>) -> Result<String> {
    let _g = locked(home);
    let mut v = read_transfers(home);
    // a few at most: someone asking over and over does not grow the file
    if v.len() >= 32 {
        v.remove(0);
    }
    let code = random_hex(10);
    v.push(Transfer {
        hash: sha(&code),
        expires: now() + TRANSFER_SECS,
        from: from.map(String::from),
    });
    write_transfers(home, &v)?;
    Ok(code)
}

/// Throw the pending pairing code away.
fn cancel_pairing(home: &Path) {
    let _g = locked(home);
    let _ = std::fs::remove_file(pairing_path(home));
}

/// Whose token this is (the phone's id), if it is a paired phone's.
/// What the public address makes of a token.
enum Public {
    /// A paired phone, used within the last two weeks: its id and name.
    Ok(String, String),
    /// Paired, but not used for two weeks.
    Idle,
    No,
}

/// Like [`authorize`], for the public address: a phone left unused for [`PUBLIC_IDLE`] is
/// refused there (a lost or copied login stops working on its own).
fn authorize_public(home: &Path, token: &str) -> Public {
    let last = {
        let _g = locked(home);
        let h = sha(token);
        list(home)
            .into_iter()
            .find(|p| same(&p.hash, &h))
            .map(|p| p.last_seen)
    };
    match last {
        None => Public::No,
        Some(seen) if now().saturating_sub(seen) > PUBLIC_IDLE => Public::Idle,
        // not marked as seen: only use at home or over Tailscale keeps the internet address open
        // (a copied token used only from outside would otherwise never run out)
        Some(_) => {
            let h = sha(token);
            match list(home).into_iter().find(|p| same(&p.hash, &h)) {
                Some(p) => Public::Ok(p.id, p.name),
                None => Public::No,
            }
        }
    }
}

/// Whether `token` belongs to a paired phone, without counting it as a use (no "last seen"
/// update): for checks made before a request is fully read.
fn is_paired(home: &Path, token: &str) -> bool {
    let _g = locked(home);
    let h = sha(token);
    list(home).iter().any(|p| same(&p.hash, &h))
}

pub fn authorize(home: &Path, token: &str) -> Option<String> {
    let _g = locked(home);
    let h = sha(token);
    let mut v = list(home);
    let at = v.iter().position(|p| same(&p.hash, &h))?;
    // note when it was last seen, at most once a minute
    if now().saturating_sub(v[at].last_seen) >= 60 {
        v[at].last_seen = now();
        let _ = save(home, &v);
    }
    Some(v[at].id.clone())
}

// ---------------------------------------------------------------- the consoles

/// What the page needs from the consoles (the host implements it).
/// A console's text, its cursor (line, column), and each line's colored runs.
pub type Styled = (String, Option<(usize, usize)>, Vec<Vec<serde_json::Value>>);

pub trait Consoles: Send + Sync {
    fn list(&self) -> Vec<Listed>;
    /// Its screen and scrollback as text, the last `lines` lines.
    fn text(&self, target: &str, lines: u32) -> Option<String>;
    /// Like `text`, with where the cursor is in it (line, column), when it shows.
    fn screen(&self, target: &str, lines: u32) -> Option<(String, Option<(usize, usize)>)> {
        self.text(target, lines).map(|t| (t, None))
    }
    /// The last line with something on it (for the list): cheap, called for every console.
    fn last_line(&self, target: &str) -> Option<String> {
        let (t, _) = self.screen(target, 200)?;
        t.lines()
            .rev()
            .map(str::trim)
            .find(|x| !x.is_empty())
            .map(String::from)
    }
    /// Like `screen`, with each line's colors: runs of `[text, fg, bg, flags]` per line.
    fn styled(&self, target: &str, lines: u32) -> Option<Styled> {
        self.screen(target, lines).map(|(t, c)| (t, c, Vec::new()))
    }
    /// Type into it. `paste`: several lines at once.
    fn input(&self, target: &str, data: &[u8], paste: bool) -> std::result::Result<(), String>;
    /// Start it again (ending its run first if it is still going); a Claude pane resumes
    /// its session.
    fn restart(&self, target: &str) -> std::result::Result<(), String>;
    /// Paste a picture (PNG) into it, as Ctrl+V with a picture does in the window: it goes on
    /// this PC's clipboard and the console gets Alt+V (Claude Code reads it from there).
    fn paste_image(&self, target: &str, _png: &[u8]) -> std::result::Result<(), String> {
        Err(format!("pictures can't be pasted into {target} here"))
    }
}

/// The most a picture from the phone may be (the page makes it smaller before it sends it).
const PICTURE_MAX: usize = 12 * 1024 * 1024;

/// "working" (printed just now), "quiet" (waiting, probably for you) or "ended".
pub fn state_of(l: &Listed) -> &'static str {
    if l.exit.is_some() {
        "ended"
    } else if l.quiet_ms < 2500 {
        "working"
    } else {
        "quiet"
    }
}

/// What a key button types.
pub fn key_bytes(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "enter" => b"\r",
        "esc" => b"\x1b",
        "tab" => b"\t",
        "backspace" => b"\x7f",
        "ctrl-c" => b"\x03",
        "ctrl-d" => b"\x04",
        "ctrl-l" => b"\x0c",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "pgup" => b"\x1b[5~",
        "pgdn" => b"\x1b[6~",
        "ins" => b"\x1b[2~",
        "del" => b"\x1b[3~",
        "f1" => b"\x1bOP",
        "f2" => b"\x1bOQ",
        "f3" => b"\x1bOR",
        "f4" => b"\x1bOS",
        "f5" => b"\x1b[15~",
        "f6" => b"\x1b[17~",
        "f7" => b"\x1b[18~",
        "f8" => b"\x1b[19~",
        "f9" => b"\x1b[20~",
        "f10" => b"\x1b[21~",
        "f11" => b"\x1b[23~",
        "f12" => b"\x1b[24~",
        _ => return None,
    })
}

// ---------------------------------------------------------------- requests

/// A request as the handler sees it.
pub struct Req {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    /// It came in through the public address (Tailscale Funnel): stricter rules.
    pub public: bool,
}

/// An answer: status, content type, body.
pub struct Resp(pub u16, pub &'static str, pub Vec<u8>);

fn json(status: u16, v: serde_json::Value) -> Resp {
    Resp(status, "application/json", v.to_string().into_bytes())
}

fn err(status: u16, msg: &str) -> Resp {
    json(status, serde_json::json!({ "error": msg }))
}

/// This PC's identity for phones: a random id made once and kept (`state/phone-id`). A phone
/// keeps it with the addresses it was given, and only trusts an address that answers with it,
/// so an address that has since gone to another device is not mistaken for this PC.
fn pc_id(home: &Path) -> String {
    let p = home.join("state").join("phone-id");
    if let Some(id) = std::fs::read_to_string(&p)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 16)
    {
        return id;
    }
    let id = random_hex(8);
    let _ = write_atomic(&p, &id);
    id
}

/// Failed tries by address: (how many, since when).
type FailMap = Mutex<HashMap<IpAddr, (u32, Instant)>>;

/// Everything a request needs.
pub struct Ctx {
    pub home: PathBuf,
    pub api: Arc<dyn Consoles>,
    fails: FailMap,
    /// The public address's failures: per caller, and all of them under [`PUBLIC_KEY`].
    public_fails: FailMap,
    pair_fails: AtomicU32,
    /// The addresses the page is served on now: what a phone is told, and which origins may
    /// call this server from a page loaded at another of them.
    pub addrs: Mutex<Vec<SocketAddr>>,
    /// This PC's identity for phones (see [`pc_id`]).
    pub id: String,
    /// The certificate for this PC's Tailscale name, when Tailscale gives one: the Tailscale
    /// address then also answers HTTPS (see [`crate::phone_tls`]).
    pub tls: Mutex<Option<crate::phone_tls::Tls>>,
    /// The phone settings now (kept current by [`run`]).
    pub phone: Mutex<Phone>,
    /// The public address now (`https://<name>`), while Funnel serves it.
    pub public_url: Mutex<Option<String>>,
    /// When each phone was last reported using the public address.
    public_seen: Mutex<HashMap<String, Instant>>,
    /// Set when a newer run of the page took over: what this one still streams ends.
    closed: AtomicBool,
}

impl Ctx {
    pub fn new(home: PathBuf, api: Arc<dyn Consoles>) -> Ctx {
        let id = pc_id(&home);
        Ctx {
            home,
            api,
            fails: Mutex::new(HashMap::new()),
            public_fails: Mutex::new(HashMap::new()),
            pair_fails: AtomicU32::new(0),
            addrs: Mutex::new(Vec::new()),
            id,
            tls: Mutex::new(None),
            phone: Mutex::new(Phone::default()),
            public_url: Mutex::new(None),
            public_seen: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
        }
    }

    /// The origins of this PC's own addresses ("http://100.64.0.1:7899").
    fn origins(&self) -> Vec<String> {
        let addrs = self.addrs.lock().map(|a| a.clone()).unwrap_or_default();
        let mut v: Vec<String> = addrs.iter().map(|a| format!("http://{a}")).collect();
        v.extend(addrs.iter().filter_map(|a| self.https_url(*a)));
        if let Some(u) = self.public_url.lock().ok().and_then(|u| u.clone()) {
            v.push(u);
        }
        v
    }

    /// `https://<tailscale name>:<port>` for the Tailscale address, when there is a certificate.
    fn https_url(&self, a: SocketAddr) -> Option<String> {
        if kind_of(a.ip()) != "tailscale" {
            return None;
        }
        let tls = self.tls.lock().ok()?;
        tls.as_ref()
            .map(|t| format!("https://{}:{}", t.name, a.port()))
    }

    fn phone(&self) -> Phone {
        self.phone.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// A phone connected: logged, and told to the window (which shows a notification). Over
    /// Wi-Fi or Tailscale only when it comes back after 30 minutes away; over the public address
    /// at most every 10 minutes, however often it asks, so a use you didn't make is noticed.
    fn seen(&self, name: &str, via: &str) {
        let key = format!("{via}|{name}");
        let mut m = self.public_seen.lock().unwrap_or_else(|e| e.into_inner());
        let last = m.get(&key).copied();
        let tell = if via == "public" {
            last.is_none_or(|at| at.elapsed() >= Duration::from_secs(600))
        } else {
            // the last time it asked anything: a phone checking every few seconds is no news
            m.insert(key.clone(), Instant::now());
            last.is_none_or(|at| at.elapsed() >= Duration::from_secs(1800))
        };
        if !tell {
            return;
        }
        m.insert(key, Instant::now());
        drop(m);
        let how = match via {
            "public" => "the internet address",
            "tailscale" => "Tailscale",
            _ => "Wi-Fi",
        };
        crate::log::write(&self.home, "phone", &format!("{name} connected over {how}"));
        let note = serde_json::json!({ "name": name, "via": via, "at": now() }).to_string();
        let _ = write_atomic(&phone_seen_path(&self.home), &note);
    }

    /// The address a phone should use: HTTPS for Tailscale when there is a certificate.
    fn url_of(&self, a: SocketAddr) -> String {
        self.https_url(a).unwrap_or_else(|| format!("http://{a}"))
    }

    /// Whether a page loaded from `origin` may call this server: only one loaded from one of
    /// this PC's own addresses (a phone that has the page from Tailscale asking the Wi-Fi
    /// address, and the other way round).
    pub fn allowed_origin(&self, origin: &str) -> bool {
        self.origins()
            .iter()
            .any(|o| o.eq_ignore_ascii_case(origin))
    }

    /// A caller of the public address: failures counted on their own, and against the ceiling
    /// for all of them.
    fn public_blocked(&self, client: Option<IpAddr>) -> bool {
        let all = self.count(&self.public_fails, PUBLIC_KEY, PUBLIC_WINDOW) >= PUBLIC_FAILS_ALL;
        let one = client
            .is_some_and(|c| self.count(&self.public_fails, c, PUBLIC_WINDOW) >= PUBLIC_FAILS);
        all || one
    }

    fn public_failed(&self, client: Option<IpAddr>) {
        Self::bump(&self.public_fails, PUBLIC_KEY, PUBLIC_WINDOW);
        if let Some(c) = client {
            Self::bump(&self.public_fails, c, PUBLIC_WINDOW);
        }
    }

    fn count(&self, map: &FailMap, key: IpAddr, window: Duration) -> u32 {
        let m = map.lock().unwrap_or_else(|e| e.into_inner());
        match m.get(&key) {
            Some((n, at)) if at.elapsed() < window => *n,
            _ => 0,
        }
    }

    fn bump(map: &FailMap, key: IpAddr, window: Duration) {
        let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > 1000 {
            m.retain(|_, (_, at)| at.elapsed() < window);
            if m.len() > 1000 {
                // a flood of made-up addresses: forget them, but keep the ceiling
                let all = m.get(&PUBLIC_KEY).copied();
                m.clear();
                if let Some(a) = all {
                    m.insert(PUBLIC_KEY, a);
                }
            }
        }
        let e = m.entry(key).or_insert((0, Instant::now()));
        if e.1.elapsed() >= window {
            *e = (0, Instant::now());
        }
        e.0 += 1;
    }

    fn blocked(&self, ip: IpAddr) -> bool {
        let (limit, window) = (FAILS, FAIL_WINDOW);
        let mut m = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        match m.get(&ip) {
            Some((n, at)) if at.elapsed() < window => *n >= limit,
            Some(_) => {
                m.remove(&ip);
                false
            }
            None => false,
        }
    }

    fn failed(&self, ip: IpAddr) {
        let mut m = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > 1000 {
            // a flood of different addresses: forget the old ones rather than grow
            m.retain(|_, (_, at)| at.elapsed() < FAIL_WINDOW);
            if m.len() > 1000 {
                m.clear();
            }
        }
        let e = m.entry(ip).or_insert((0, Instant::now()));
        if e.1.elapsed() >= FAIL_WINDOW {
            *e = (0, Instant::now());
        }
        e.0 += 1;
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match (
                    (b[i + 1] as char).to_digit(16),
                    (b[i + 2] as char).to_digit(16),
                ) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 3;
                        continue;
                    }
                    _ => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(q: &str) -> HashMap<String, String> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(p), String::new()),
        })
        .collect()
}

/// Read one request (limits: 16 KB of headers, 64 KB of body).
/// `big`: may this request (its path and headers) send a body up to `PICTURE_MAX`? Asked before
/// the body is read, so only a paired phone can send that much.
fn read_request(
    s: &mut impl Read,
    big: impl Fn(&str, &HashMap<String, String>) -> bool,
) -> Result<Req, &'static str> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > 16 * 1024 {
            return Err("headers too large");
        }
        let n = s.read(&mut chunk).map_err(|_| "read failed")?;
        if n == 0 {
            return Err("closed");
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().ok_or("empty")?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or("no method")?.to_string();
    let target = parts.next().ok_or("no path")?;
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let max = if big(path, &headers) {
        PICTURE_MAX
    } else {
        64 * 1024
    };
    if len > max {
        return Err("body too large");
    }
    let mut body = buf[end + 4..].to_vec();
    while body.len() < len {
        let n = s.read(&mut chunk).map_err(|_| "read failed")?;
        if n == 0 {
            return Err("closed");
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Ok(Req {
        method,
        path: path.to_string(),
        query: parse_query(q),
        headers,
        body,
        public: false,
    })
}

/// What the phone may keep. The page and its icons are the same for everybody and hold nothing
/// secret: kept for a week, the Home Screen icon can start (and show the "can't reach your PC"
/// screen, or reach another address) when the address it was added from does not answer, instead of
/// Safari's own error page. The page checks its version against the PC's and renews itself.
/// Everything else (the API) is never kept.
fn cache_control(r: &Resp) -> &'static str {
    let page_or_icon = r.0 == 200 && (r.1 == "text/html" || r.1.starts_with("image/"));
    if page_or_icon {
        "max-age=604800"
    } else {
        "no-store"
    }
}

fn write_response(s: &mut impl Write, r: &Resp, cors: Option<&str>, origins: &[String]) {
    let reason = match r.0 {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        429 => "Too Many Requests",
        _ => "Error",
    };
    // text says its encoding; a picture does not
    let content_type = if r.1.starts_with("image/") {
        r.1.to_string()
    } else {
        format!("{}; charset=utf-8", r.1)
    };
    // a page may call this PC's other addresses, and no one else's
    let connect = if origins.is_empty() {
        String::new()
    } else {
        format!(" {}", origins.join(" "))
    };
    let cors_headers = match cors {
        Some(o) => format!(
            "Access-Control-Allow-Origin: {o}\r\nVary: Origin\r\nAccess-Control-Allow-Headers: authorization, content-type\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Max-Age: 600\r\n"
        ),
        None => String::new(),
    };
    // a stream has no length: it ends when the connection closes
    let length = if r.1 == STREAM {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", r.2.len())
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {content_type}\r\n{length}\
         Cache-Control: {cache}\r\nVary: User-Agent\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         {cors_headers}\
         Content-Security-Policy: default-src 'self'; img-src 'self' blob:; connect-src 'self'{connect}; script-src 'unsafe-inline'; worker-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'\r\n\
         Connection: close\r\n\r\n",
        r.0,
        cache = cache_control(r)
    );
    let _ = s.write_all(head.as_bytes());
    if r.1 != STREAM {
        let _ = s.write_all(&r.2);
    }
    let _ = s.flush();
}

/// "Space › pane" for a console, from the config (else the raw target).
/// What the phone shows about a console besides its text.
struct ConsoleInfo {
    space: String,
    pane: String,
    /// The pane's color, else its space's (`#rrggbb`), or "".
    color: String,
    agent: bool,
    /// Its place in the config (spaces in order, their panes in order).
    order: usize,
}

fn console_info(home: &Path) -> HashMap<String, ConsoleInfo> {
    let mut m = HashMap::new();
    if let Ok(cfg) = crate::store::Home::found_at(home).load() {
        let mut n = 0;
        for s in &cfg.spaces {
            for p in &s.panes {
                m.insert(
                    format!("{}/{}", s.id, p.id),
                    ConsoleInfo {
                        space: s.name.clone().unwrap_or_else(|| s.id.clone()),
                        pane: p.name.clone().unwrap_or_else(|| p.id.clone()),
                        color: p
                            .color
                            .clone()
                            .or_else(|| s.color.clone())
                            .unwrap_or_default(),
                        agent: p.agent.is_some(),
                        order: n,
                    },
                );
                n += 1;
            }
        }
    }
    m
}

pub fn names(home: &Path) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Ok(cfg) = crate::store::Home::found_at(home).load() {
        for s in &cfg.spaces {
            for p in &s.panes {
                m.insert(
                    format!("{}/{}", s.id, p.id),
                    format!(
                        "{} › {}",
                        s.name.as_deref().unwrap_or(&s.id),
                        p.name.as_deref().unwrap_or(&p.id)
                    ),
                );
            }
        }
    }
    m
}

/// The page for this browser. Apple's phones and tablets read the page's manifest when it loads and
/// give a Home Screen copy the manifest's start address, which carries no login code; taking the
/// link out afterwards is too late. So they are sent the page without it (they use the address the
/// page is at, which does carry the code). Others get it: their installed app shares the login.
fn page_for(user_agent: &str) -> Vec<u8> {
    const LINK: &str = "<link rel=\"manifest\" href=\"/manifest.webmanifest\">";
    // an iPad can say it is a Mac: no Mac needs the manifest either
    let apple = ["iPhone", "iPad", "iPod", "Macintosh"]
        .iter()
        .any(|k| user_agent.contains(k));
    let page = PAGE.replace("__VERSION__", &page_version());
    if apple {
        page.replace(LINK, "").into_bytes()
    } else {
        page.into_bytes()
    }
}

/// Answer one request. `ip` is who sent it.
pub fn handle(ctx: &Ctx, req: &Req, ip: IpAddr) -> Resp {
    if req.method == "GET" {
        // the page and what is needed to install it: nothing secret in any of it
        match req.path.as_str() {
            "/" => {
                // so it can be seen which address a phone reached the page through, and whether
                // a Home Screen copy came with a code to log in with
                let with_code = if req.query.contains_key("t") {
                    " with a transfer code"
                } else {
                    ""
                };
                crate::log::write(
                    &ctx.home,
                    "phone",
                    &format!("page opened from {ip}{with_code}"),
                );
                let ua = req
                    .headers
                    .get("user-agent")
                    .map(String::as_str)
                    .unwrap_or("");
                return Resp(200, "text/html", page_for(ua));
            }
            "/manifest.webmanifest" => {
                return Resp(
                    200,
                    "application/manifest+json",
                    manifest().to_string().into_bytes(),
                )
            }
            "/apple-touch-icon.png" => return Resp(200, "image/png", ICON_180.to_vec()),
            "/icon-192.png" => return Resp(200, "image/png", ICON_192.to_vec()),
            "/icon-512.png" => return Resp(200, "image/png", ICON_512.to_vec()),
            // keeps the page so it starts with no connection (browsers allow it on HTTPS only)
            "/sw.js" => return Resp(200, "text/javascript", SERVICE_WORKER.as_bytes().to_vec()),
            _ => {}
        }
    }
    if !req.path.starts_with("/api/") {
        return err(404, "not found");
    }
    // over the public address failures count per caller (as Tailscale tells it) and all
    // together, against tighter limits
    let client = if req.public { forwarded_for(req) } else { None };
    let fail = || {
        if req.public {
            ctx.public_failed(client)
        } else {
            ctx.failed(ip)
        }
    };
    let blocked = if req.public {
        ctx.public_blocked(client)
    } else {
        ctx.blocked(ip)
    };
    if blocked {
        return err(429, "too many wrong tries; wait a few minutes");
    }
    // "are you there?": a phone tests which of the PC's addresses answers. Nothing in it.
    if req.method == "GET" && req.path == "/api/ping" {
        // the version lets a page the phone kept see that the PC has a newer one
        return json(
            200,
            serde_json::json!({ "ok": true, "id": ctx.id, "version": page_version() }),
        );
    }
    // pairing: no token yet. Never over the public address: a phone pairs at home or over
    // Tailscale, and only then can use the public one
    // The one exception: a transfer code, which a phone that is already logged in gets to carry
    // its login to another of the PC's addresses (20 random characters, once, half an hour).
    if req.public && req.path == "/api/pair" {
        let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let code = v["code"].as_str().unwrap_or("");
        let name = v["name"].as_str().unwrap_or("");
        return match redeem_transfer(&ctx.home, code, name) {
            Some(token) => {
                crate::log::write(
                    &ctx.home,
                    "phone",
                    "a paired phone carried its login to the internet address",
                );
                json(200, serde_json::json!({ "token": token }))
            }
            None => {
                fail();
                crate::log::write(
                    &ctx.home,
                    "phone",
                    "refused a pairing over the internet address",
                );
                err(
                    403,
                    "pair this phone at home or over Tailscale first; the internet address only works for phones already paired",
                )
            }
        };
    }
    if req.path == "/api/pair" {
        if req.method != "POST" {
            return err(405, "POST only");
        }
        let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
        let code = v["code"].as_str().unwrap_or("");
        let name = v["name"].as_str().unwrap_or("");
        return match redeem_checked(&ctx.home, code, name) {
            Ok(token) => {
                crate::log::write(&ctx.home, "phone", &format!("paired a phone from {ip}"));
                ctx.pair_fails.store(0, Ordering::Relaxed);
                json(200, serde_json::json!({ "token": token }))
            }
            Err(why) => {
                // what happened, never the code itself
                crate::log::write(
                    &ctx.home,
                    "phone",
                    &format!("pairing from {ip} failed: {why}"),
                );
                // only a wrong code is a wrong guess: a page that asks again after the code was
                // used, or with one that ran out, must not lock the phone out or throw away a
                // new code
                if why == "wrong pairing code" {
                    fail();
                }
                if why == "wrong pairing code"
                    && ctx.pair_fails.fetch_add(1, Ordering::Relaxed) + 1 >= PAIR_TRIES
                {
                    cancel_pairing(&ctx.home);
                    ctx.pair_fails.store(0, Ordering::Relaxed);
                    crate::log::write(
                        &ctx.home,
                        "phone",
                        "too many wrong codes: the pairing code was thrown away",
                    );
                }
                err(
                    401,
                    match why {
                        "no pairing code is waiting" => {
                            "no code is waiting: make a new one on the PC (it works once)"
                        }
                        "the pairing code has run out" => {
                            "that code has run out: make a new one on the PC"
                        }
                        _ => "that code is wrong",
                    },
                )
            }
        };
    }
    // everything else needs a paired phone
    let token = req
        .headers
        .get("authorization")
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or("");
    let me: String;
    if req.public {
        match authorize_public(&ctx.home, token) {
            Public::Ok(id, name) => {
                ctx.seen(&name, "public");
                me = id;
            }
            Public::Idle => {
                fail();
                return err(
                    401,
                    "this phone hasn't been used for two weeks: open the page once at home or over Tailscale",
                );
            }
            Public::No => {
                fail();
                return err(401, "not paired");
            }
        }
        // watch only: nothing that types, restarts, or makes another login
        let typing = matches!(
            req.path.as_str(),
            "/api/send" | "/api/paste" | "/api/restart" | "/api/transfer"
        );
        if typing && ctx.phone().public_read_only {
            return err(403, "over the internet address this phone can only watch");
        }
    } else {
        let Some(id) = authorize(&ctx.home, token) else {
            fail();
            return err(401, "not paired");
        };
        let name = list(&ctx.home)
            .into_iter()
            .find(|p| p.id == id)
            .map(|p| p.name)
            .unwrap_or(id.clone());
        ctx.seen(&name, kind_of(ip));
        me = id;
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/consoles") => {
            let names = names(&ctx.home);
            let info = console_info(&ctx.home);
            let mut list = ctx.api.list();
            // in the order of the config: spaces, then their panes
            let order = |t: &str| info.get(t).map(|i| i.order).unwrap_or(usize::MAX);
            list.sort_by(|a, b| {
                order(&a.target)
                    .cmp(&order(&b.target))
                    .then(a.target.cmp(&b.target))
            });
            let items: Vec<_> = list
                .iter()
                .map(|l| {
                    let i = info.get(&l.target);
                    // what it printed last: its last line with something on it
                    let last = ctx
                        .api
                        .last_line(&l.target)
                        .map(|x| x.chars().take(120).collect::<String>())
                        .unwrap_or_default();
                    serde_json::json!({
                        "target": l.target,
                        "name": names.get(&l.target).cloned().unwrap_or_else(|| l.target.clone()),
                        "space": i.map(|i| i.space.clone()).unwrap_or_default(),
                        "pane": i.map(|i| i.pane.clone()).unwrap_or_else(|| l.target.clone()),
                        "color": i.map(|i| i.color.clone()).unwrap_or_default(),
                        "agent": i.is_some_and(|i| i.agent),
                        "last": last,
                        "state": state_of(l),
                        "quiet_ms": l.quiet_ms,
                        "exit": l.exit,
                    })
                })
                .collect();
            json(200, serde_json::json!({ "consoles": items }))
        }
        ("GET", "/api/read") => {
            let target = req.query.get("target").map(String::as_str).unwrap_or("");
            let lines: u32 = req
                .query
                .get("lines")
                .and_then(|v| v.parse().ok())
                .unwrap_or(120)
                .clamp(1, 2000);
            let state = ctx
                .api
                .list()
                .iter()
                .find(|l| l.target == target)
                .map(state_of);
            match (ctx.api.styled(target, lines), state) {
                (Some((text, cursor, runs)), Some(state)) => json(
                    200,
                    serde_json::json!({ "text": text, "state": state, "cursor": cursor, "runs": runs }),
                ),
                _ => err(404, "no such console"),
            }
        }
        // the console as it changes, one JSON line each time (see `stream`)
        ("GET", "/api/stream") => {
            let target = req.query.get("target").map(String::as_str).unwrap_or("");
            if ctx.api.list().iter().any(|l| l.target == target) {
                Resp(200, STREAM, target.as_bytes().to_vec())
            } else {
                err(404, "no such console")
            }
        }
        // a picture from the phone into a console (the body is the PNG itself)
        ("POST", "/api/paste") => {
            let target = req.query.get("target").map(String::as_str).unwrap_or("");
            if !req.body.starts_with(b"\x89PNG\r\n\x1a\n") {
                return err(400, "send a PNG picture");
            }
            match ctx.api.paste_image(target, &req.body) {
                Ok(()) => {
                    crate::log::write(
                        &ctx.home,
                        "phone",
                        &format!(
                            "pasted a picture ({} KB) into {target} from {ip}",
                            req.body.len() / 1024
                        ),
                    );
                    json(200, serde_json::json!({ "ok": true }))
                }
                Err(e) => err(400, &e),
            }
        }
        ("POST", "/api/send") => {
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
            let target = v["target"].as_str().unwrap_or("");
            let mut data: Vec<u8> = Vec::new();
            if let Some(t) = v["text"].as_str() {
                data.extend_from_slice(t.as_bytes());
            }
            if let Some(k) = v["key"].as_str() {
                match key_bytes(k) {
                    Some(b) => data.extend_from_slice(b),
                    None => return err(400, "unknown key"),
                }
            }
            if v["enter"].as_bool().unwrap_or(false) {
                data.push(b'\r');
            }
            if data.is_empty() {
                return err(400, "nothing to type");
            }
            let paste = v["text"].as_str().is_some_and(|t| t.contains('\n'));
            match ctx.api.input(target, &data, paste) {
                Ok(()) => json(200, serde_json::json!({ "ok": true })),
                Err(e) => err(404, &e),
            }
        }
        ("GET", "/api/connection") => {
            // the PC's addresses, so the phone can pick the one that works where it is
            let list: Vec<_> = ctx
                .addrs
                .lock()
                .map(|a| a.clone())
                .unwrap_or_default()
                .iter()
                .map(|a| {
                    // the plain address too: a page on the Wi-Fi address (plain HTTP) can use it
                    // for Tailscale with no name to look up (a phone may not know Tailscale's
                    // names) and no HTTPS to set up; Tailscale encrypts it anyway
                    serde_json::json!({
                        "kind": kind_of(a.ip()),
                        "url": ctx.url_of(*a),
                        "plain": format!("http://{a}"),
                    })
                })
                .collect();
            let mut list = list;
            if let Some(u) = ctx.public_url.lock().ok().and_then(|u| u.clone()) {
                list.push(serde_json::json!({ "kind": "public", "url": u }));
            }
            json(200, serde_json::json!({ "id": ctx.id, "addresses": list }))
        }
        ("POST", "/api/transfer") => match new_transfer(&ctx.home, Some(&me)) {
            Ok(code) => {
                crate::log::write(
                    &ctx.home,
                    "phone",
                    &format!("transfer code made for a Home Screen copy ({ip})"),
                );
                json(
                    200,
                    serde_json::json!({ "code": code, "expires_in": TRANSFER_SECS }),
                )
            }
            Err(_) => err(500, "could not make a code"),
        },
        // push notifications to this phone (see `crate::push`)
        ("GET", "/api/push/key") => match crate::push::public_key(&ctx.home) {
            Ok(k) => json(200, serde_json::json!({ "key": k })),
            Err(_) => err(500, "no push key"),
        },
        ("POST", "/api/push/subscribe") => {
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
            match crate::push::subscribe(
                &ctx.home,
                &me,
                v["endpoint"].as_str().unwrap_or(""),
                v["keys"]["p256dh"].as_str().unwrap_or(""),
                v["keys"]["auth"].as_str().unwrap_or(""),
            ) {
                Ok(()) => {
                    crate::log::write(&ctx.home, "phone", "a phone turned notifications on");
                    json(200, serde_json::json!({ "ok": true }))
                }
                Err(e) => err(400, &format!("{e:#}")),
            }
        }
        // the console of the last notification sent to this phone, and how long ago
        ("GET", "/api/push/last") => match crate::push::last_sent(&ctx.home, &me) {
            Some((target, at)) => json(
                200,
                serde_json::json!({ "target": target, "at": at, "age": now().saturating_sub(at) }),
            ),
            None => json(
                200,
                serde_json::json!({ "target": "", "at": 0, "age": u64::MAX }),
            ),
        },
        ("POST", "/api/push/unsubscribe") => {
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
            crate::push::unsubscribe(&ctx.home, &me, v["endpoint"].as_str().unwrap_or(""));
            json(200, serde_json::json!({ "ok": true }))
        }
        ("POST", "/api/push/test") => {
            let msg = crate::push::Message {
                title: "AgentDeck",
                body: "Notifications work on this phone.",
                target: "",
            };
            let sent = crate::push::send(&ctx.home, &msg, Some(&me));
            json(200, serde_json::json!({ "sent": sent }))
        }
        ("POST", "/api/restart") => {
            let v: serde_json::Value = serde_json::from_slice(&req.body).unwrap_or_default();
            let target = v["target"].as_str().unwrap_or("");
            match ctx.api.restart(target) {
                Ok(()) => {
                    crate::log::write(&ctx.home, "phone", &format!("restarted {target} from {ip}"));
                    json(200, serde_json::json!({ "ok": true }))
                }
                Err(e) => err(400, &e),
            }
        }
        _ => err(404, "not found"),
    }
}

/// A phone's connection: plain HTTP, or HTTPS with the Tailscale certificate.
enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(b),
            Conn::Tls(s) => s.read(b),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(b),
            Conn::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

/// A TLS connection starts with a handshake record (0x16); a plain request with a letter.
fn looks_like_tls(first: u8) -> bool {
    first == 0x16
}

fn serve_conn(ctx: &Ctx, s: TcpStream, public: bool) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let ip = s
        .peer_addr()
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    // HTTPS on the same port: only when there is a certificate and the phone starts a handshake
    let mut first = [0u8; 1];
    let tls = match s.peek(&mut first) {
        Ok(1) if looks_like_tls(first[0]) => ctx
            .tls
            .lock()
            .ok()
            .and_then(|t| t.as_ref().map(|t| t.config.clone())),
        _ => None,
    };
    let mut s = match tls {
        Some(config) => match rustls::ServerConnection::new(config) {
            Ok(c) => Conn::Tls(Box::new(rustls::StreamOwned::new(c, s))),
            Err(_) => return,
        },
        None => Conn::Plain(s),
    };
    let mut cors: Option<String> = None;
    let mut token = String::new();
    let paired = |path: &str, h: &HashMap<String, String>| {
        path == "/api/paste"
            && h.get("authorization")
                .and_then(|v| v.strip_prefix("Bearer "))
                .is_some_and(|t| is_paired(&ctx.home, t))
    };
    let resp = match read_request(&mut s, paired) {
        Ok(mut req) => {
            req.public = public;
            cors = req
                .headers
                .get("origin")
                .filter(|o| ctx.allowed_origin(o))
                .cloned();
            token = req
                .headers
                .get("authorization")
                .and_then(|v| v.strip_prefix("Bearer "))
                .unwrap_or_default()
                .to_string();
            if req.method == "OPTIONS" && req.path.starts_with("/api/") {
                // the browser's question before a call from another address
                if cors.is_some() {
                    Resp(204, "text/plain", Vec::new())
                } else {
                    err(403, "not from here")
                }
            } else {
                handle(ctx, &req, ip)
            }
        }
        Err(_) => err(400, "bad request"),
    };
    write_response(&mut s, &resp, cors.as_deref(), &ctx.origins());
    if resp.0 == 200 && resp.1 == STREAM {
        let target = String::from_utf8_lossy(&resp.2).into_owned();
        stream(ctx, &mut s, &target, &token, public);
    }
}

/// Send the console's text and state each time they change (checked 10 times a second), a line
/// of JSON each; `{}` every 10 s when nothing changed, so a connection that died is noticed on
/// both ends. Ends when the console is gone, the page is switched off (or restarted, or the
/// public address taken away), the phone went away or was unpaired (checked every 10 s), or
/// after `STREAM_MAX`.
fn stream(ctx: &Ctx, s: &mut impl Write, target: &str, token: &str, public: bool) {
    let started = std::time::Instant::now();
    let mut beat = std::time::Instant::now();
    let mut last = String::new();
    let mut last_state = "";
    let mut checked = std::time::Instant::now();
    // the text is made again only when the console printed since (it can be 2 MB to go through)
    let mut drawn: Option<std::time::Instant> = None;
    while started.elapsed() < STREAM_MAX {
        let Some(l) = ctx.api.list().into_iter().find(|l| l.target == target) else {
            let _ = s.write_all(b"{\"gone\":true}\n");
            break;
        };
        // closing the listener leaves open connections alone: a live screen has to look itself
        let p = ctx.phone();
        if ctx.closed.load(Ordering::Relaxed) || !p.enabled || (public && !p.public) {
            break;
        }
        // a phone unpaired meanwhile gets nothing more
        if checked.elapsed() >= Duration::from_secs(10) {
            if !is_paired(&ctx.home, token) {
                break;
            }
            checked = std::time::Instant::now();
        }
        let state = state_of(&l);
        let printed = drawn.is_none_or(|d| {
            Duration::from_millis(l.quiet_ms) < d.elapsed() + Duration::from_millis(100)
        });
        let mut out = None;
        if printed || state != last_state || beat.elapsed() >= Duration::from_secs(10) {
            drawn = Some(std::time::Instant::now());
            last_state = state;
            let (text, cursor, runs) = ctx.api.styled(target, 300).unwrap_or_default();
            let line =
                serde_json::json!({ "text": text, "state": state, "cursor": cursor, "runs": runs })
                    .to_string();
            if line != last {
                last = line;
                out = Some(format!("{last}\n"));
            }
        }
        if out.is_none() && beat.elapsed() >= Duration::from_secs(10) {
            out = Some("{}\n".to_string());
        }
        if let Some(o) = out {
            if s.write_all(o.as_bytes()).and_then(|_| s.flush()).is_err() {
                break;
            }
            beat = std::time::Instant::now();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ---------------------------------------------------------------- addresses and serving
/// "tailscale" for an address in Tailscale's range, "lan" for a local-network one.
fn kind_of(ip: IpAddr) -> &'static str {
    match ip {
        IpAddr::V4(v4) if is_tailscale(v4) => "tailscale",
        _ => "lan",
    }
}

/// Whether `ip` is in the range Tailscale hands out.
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if is_tailscale(v4))
}

fn is_tailscale(ip: Ipv4Addr) -> bool {
    // 100.64.0.0/10, the range Tailscale hands out
    ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])
}

fn is_private(ip: Ipv4Addr) -> bool {
    ip.is_private() && !is_tailscale(ip)
}

#[cfg(windows)]
fn hidden(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(program);
    c.creation_flags(crate::util::CREATE_NO_WINDOW);
    c
}

/// This PC's Tailscale IPv4 address, if Tailscale is running.
pub fn tailscale_ip() -> Option<Ipv4Addr> {
    #[cfg(windows)]
    {
        // every address `ipconfig` lists, whatever the language; the one in Tailscale's range
        let out = hidden("ipconfig").output().ok()?;
        String::from_utf8_lossy(&out.stdout)
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter_map(|w| w.parse::<Ipv4Addr>().ok())
            .find(|ip| is_tailscale(*ip))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// This PC's address on the local network, if it has one.
pub fn lan_ip() -> Option<Ipv4Addr> {
    // connecting a UDP socket sends nothing; it only picks the address the PC would use
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if is_private(ip) => Some(ip),
        _ => None,
    }
}

/// The addresses the page listens on (and that a phone can reach).
pub fn addresses(p: &Phone) -> Vec<IpAddr> {
    if !p.bind.is_empty() {
        return p.bind.iter().filter_map(|a| a.parse().ok()).collect();
    }
    let mut v = Vec::new();
    if matches!(p.network, PhoneNetwork::Tailscale | PhoneNetwork::Both) {
        v.extend(tailscale_ip().map(IpAddr::V4));
    }
    if matches!(p.network, PhoneNetwork::Lan | PhoneNetwork::Both) {
        v.extend(lan_ip().map(IpAddr::V4));
    }
    v
}

/// The links a phone opens to pair with `code`, one per address. `https_name`: this PC's
/// Tailscale name when the page has a certificate for it (the Tailscale link is HTTPS then).
pub fn pairing_urls(p: &Phone, code: &str, https_name: Option<&str>) -> Vec<String> {
    addresses(p)
        .iter()
        .map(|ip| match https_name {
            Some(name) if kind_of(*ip) == "tailscale" => {
                format!("https://{name}:{}/#pair={code}", p.port)
            }
            _ => format!(
                "http://{}:{}/#pair={code}",
                SocketAddr::new(*ip, 0).ip(),
                p.port
            ),
        })
        .collect()
}

/// This PC's Tailscale name if the phone page serves HTTPS for it now (for pairing links).
pub fn https_name(home: &Path) -> Option<String> {
    let st = crate::phone_tls::status(home);
    st.on.then_some(st.name)
}

/// A QR code for `text`: rows of dark (true) and light modules.
pub fn qr(text: &str) -> Option<Vec<Vec<bool>>> {
    let c = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let w = c.width();
    let colors = c.to_colors();
    Some(
        (0..w)
            .map(|y| {
                (0..w)
                    .map(|x| colors[y * w + x] == qrcode::Color::Dark)
                    .collect()
            })
            .collect(),
    )
}

/// One listening address, served until `stop` is set.
fn listen(addr: SocketAddr, ctx: Arc<Ctx>, stop: Arc<AtomicBool>, public: bool) -> Result<()> {
    let l = TcpListener::bind(addr).with_context(|| format!("listening on {addr}"))?;
    l.set_nonblocking(true)?;
    let busy = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match l.accept() {
                Ok((s, _)) => {
                    if busy.load(Ordering::Relaxed) >= MAX_CONNS {
                        continue; // dropped: it closes
                    }
                    let _ = s.set_nonblocking(false);
                    let (ctx, busy) = (ctx.clone(), busy.clone());
                    busy.fetch_add(1, Ordering::Relaxed);
                    std::thread::spawn(move || {
                        serve_conn(&ctx, s, public);
                        busy.fetch_sub(1, Ordering::Relaxed);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(150))
                }
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    });
    Ok(())
}

/// Keep the phone page matching the settings: listen on the chosen addresses while it is on,
/// and notice changes (a setting turned on, Tailscale coming up) every half minute.
/// Runs in threads of its own and returns at once.
/// Which run of the page is the current one: `run` again replaces the one before (it stops its
/// listeners and ends within a couple of seconds), so the page can be restarted on request.
static RUN: AtomicU64 = AtomicU64::new(0);

pub fn run(home: PathBuf, api: Arc<dyn Consoles>) {
    let me = RUN.fetch_add(1, Ordering::SeqCst) + 1;
    // a panic in the loop would end the page silently for as long as the host runs (its
    // consoles keep it alive for days): say why in the log and start the loop again
    std::thread::spawn(move || loop {
        let (h, a) = (home.clone(), api.clone());
        let r = std::thread::spawn(move || run_loop(h, a, me)).join();
        // replaced by a newer run: nothing to say
        if RUN.load(Ordering::SeqCst) != me {
            break;
        }
        let why = match &r {
            Err(e) => e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "unknown".into()),
            Ok(()) => "it returned".into(),
        };
        crate::log::write(
            &home,
            "phone",
            &format!("the page stopped ({why}); starting it again"),
        );
        std::thread::sleep(Duration::from_secs(5));
    });
}

/// The page's settings. An AgentDeck left running through an update (the console host, which
/// keeps the consoles) can't read a settings file with something newer in it: the page's own
/// section is read on its own then, or the page would go off without a word. Something unknown
/// inside that section keeps it off, as it may be a new limit on who gets in.
fn page_settings(home: &Path, said: &mut bool) -> crate::model::Phone {
    let h = crate::store::Home::found_at(home);
    let why = match h.load() {
        Ok(c) => {
            *said = false;
            return c.settings.phone;
        }
        Err(e) => format!("{e:#}"),
    };
    let own = std::fs::read_to_string(h.config_path())
        .ok()
        .and_then(|t| own_section(&t));
    if !*said {
        *said = true;
        let then = match own {
            Some(_) => "the page goes by its own section",
            None => "the page is off",
        };
        crate::log::write(
            home,
            "phone",
            &format!("the settings can't be read, so {then}: {why}"),
        );
    }
    own.unwrap_or_default()
}

/// `[settings.phone]` of a settings file, whatever the rest of it says.
fn own_section(text: &str) -> Option<crate::model::Phone> {
    let file: toml::Table = toml::from_str(text).ok()?;
    file.get("settings")?.get("phone")?.clone().try_into().ok()
}

fn run_loop(home: PathBuf, api: Arc<dyn Consoles>, me: u64) {
    let born = Instant::now();
    {
        let ctx = Arc::new(Ctx::new(home.clone(), api));
        // what is being served now: its address and the flag that stops it
        let mut active: HashMap<SocketAddr, Arc<AtomicBool>> = HashMap::new();
        // when the Tailscale certificate was last asked for
        let mut tls_checked: Option<Instant> = None;
        // the public address: its listener, Funnel publishing it (a child process), and when
        // Funnel was last tried
        let mut public_listener: Option<(SocketAddr, Arc<AtomicBool>)> = None;
        let mut funnel: Option<crate::phone_tls::Funnel> = None;
        let mut funnel_tried: Option<Instant> = None;
        let mut cleaned = false;
        // the last error of each address that couldn't be listened on: said once, not every
        // two seconds while it stays the same
        let mut failing: HashMap<SocketAddr, String> = HashMap::new();
        // an unreadable settings file is said once
        let mut unreadable = false;
        loop {
            // a newer run took over: let go of everything this one serves
            if RUN.load(Ordering::SeqCst) != me {
                for (_, stop) in active.drain() {
                    stop.store(true, Ordering::Relaxed);
                }
                if let Some((_, stop)) = public_listener.take() {
                    stop.store(true, Ordering::Relaxed);
                }
                if let Some(f) = funnel.take() {
                    f.stop();
                }
                ctx.closed.store(true, Ordering::Relaxed);
                return;
            }
            let phone = page_settings(&home, &mut unreadable);
            if let Ok(mut p) = ctx.phone.lock() {
                *p = phone.clone();
            }
            let want: Vec<SocketAddr> = if phone.enabled {
                addresses(&phone)
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, phone.port))
                    .collect()
            } else {
                Vec::new()
            };
            if let Ok(mut a) = ctx.addrs.lock() {
                *a = want.clone();
            }
            // HTTPS for the Tailscale address: ask for the certificate at start, then twice a day
            // (Tailscale renews it when it gets old), and every 10 minutes while there is none
            let on_tailscale = want.iter().any(|a| kind_of(a.ip()) == "tailscale");
            let have = ctx.tls.lock().map(|t| t.is_some()).unwrap_or(false);
            let every = if have {
                Duration::from_secs(12 * 3600)
            } else {
                Duration::from_secs(600)
            };
            if !on_tailscale {
                if have {
                    if let Ok(mut t) = ctx.tls.lock() {
                        *t = None;
                    }
                }
                tls_checked = None;
            } else if tls_checked.is_none_or(|at| at.elapsed() >= every) {
                tls_checked = Some(Instant::now());
                let got = crate::phone_tls::refresh(&home);
                match (&got, have) {
                    (Some(t), false) => crate::log::write(
                        &home,
                        "phone",
                        &format!("HTTPS on for https://{}:{}", t.name, phone.port),
                    ),
                    (None, _) => {
                        let why = crate::phone_tls::status(&home).why;
                        crate::log::write(&home, "phone", &format!("no HTTPS: {why}"));
                    }
                    _ => {}
                }
                // a failed renewal keeps the certificate there is, while it lasts
                if got.is_some() || !have {
                    if let Ok(mut t) = ctx.tls.lock() {
                        *t = got;
                    }
                }
            }
            // the public address: Tailscale Funnel publishes a listener on this PC only
            // (127.0.0.1, the next port), and everything that comes in there is "public"
            let public_addr = SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                phone.port.saturating_add(1),
            );
            let tls_name = ctx
                .tls
                .lock()
                .ok()
                .and_then(|t| t.as_ref().map(|t| t.name.clone()));
            let mut want_public = phone.enabled && phone.public;
            if want_public && public_expired(&home, phone.public_hours) {
                // its time is up: turned off in the settings, as if by hand
                let h = crate::store::Home::found_at(&home);
                let _lock = h.lock();
                if let Ok(mut c) = h.load() {
                    c.settings.phone.public = false;
                    let _ = h.save(&c);
                }
                crate::log::write(&home, "phone", "the internet address turned itself off");
                want_public = false;
            }
            if !(phone.enabled && phone.public) {
                let _ = std::fs::remove_file(public_since_path(&home));
            }
            // a Funnel an older AgentDeck left on in the background: taken down, once
            if !cleaned {
                cleaned = true;
                crate::phone_tls::funnel_cleanup(public_addr.port());
            }
            // Funnel ended by itself (Tailscale restarted, signed out…): tried again below
            if funnel.as_mut().is_some_and(|f| !f.alive()) {
                funnel = None;
                if let Ok(mut u) = ctx.public_url.lock() {
                    *u = None;
                }
                crate::log::write(
                    &home,
                    "phone",
                    "Tailscale stopped publishing the internet address",
                );
                crate::phone_tls::save_funnel_status(
                    &home,
                    &crate::phone_tls::FunnelStatus {
                        why: "Tailscale stopped publishing it; trying again".into(),
                        ..Default::default()
                    },
                );
            }
            match (&tls_name, want_public) {
                (Some(name), true)
                    if funnel.is_none()
                        && funnel_tried.is_none_or(|at| at.elapsed() >= funnel_retry(&home)) =>
                {
                    funnel_tried = Some(Instant::now());
                    let mut st = crate::phone_tls::FunnelStatus {
                        until: public_until(&home, phone.public_hours),
                        ..Default::default()
                    };
                    // first our own listener, and make sure it is AgentDeck that answers there:
                    // Funnel publishes whatever listens on that port
                    if public_listener
                        .as_ref()
                        .is_some_and(|(a, _)| *a != public_addr)
                    {
                        if let Some((_, stop)) = public_listener.take() {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                    if public_listener.is_none() {
                        let stop = Arc::new(AtomicBool::new(false));
                        match listen(public_addr, ctx.clone(), stop.clone(), true) {
                            Ok(()) => {
                                crate::log::write(
                                    &home,
                                    "phone",
                                    &format!("listening on {public_addr}"),
                                );
                                public_listener = Some((public_addr, stop));
                            }
                            Err(_) => {
                                st.why = format!(
                                    "port {} on this PC is taken by another program: choose another phone port",
                                    public_addr.port()
                                );
                            }
                        }
                    }
                    if public_listener.is_some() && !answers_as(public_addr, &ctx.id) {
                        st.why = format!(
                            "something else answers on port {}: choose another phone port",
                            public_addr.port()
                        );
                    }
                    if st.why.is_empty() {
                        match crate::phone_tls::funnel_start(name, public_addr.port()) {
                            Ok(f) => {
                                let url = format!("https://{name}");
                                crate::log::write(
                                    &home,
                                    "phone",
                                    &format!("internet address on: {url}"),
                                );
                                st.on = true;
                                st.url = url.clone();
                                if let Ok(mut u) = ctx.public_url.lock() {
                                    *u = Some(url);
                                }
                                funnel = Some(f);
                            }
                            Err((why, link)) => {
                                crate::log::write(
                                    &home,
                                    "phone",
                                    &format!("no internet address: {why}"),
                                );
                                st.why = why;
                                st.enable_link = link;
                            }
                        }
                    } else {
                        crate::log::write(
                            &home,
                            "phone",
                            &format!("no internet address: {}", st.why),
                        );
                    }
                    crate::phone_tls::save_funnel_status(&home, &st);
                }
                (None, true) if funnel.is_none() => {
                    let st = crate::phone_tls::FunnelStatus {
                        why: "it needs HTTPS over Tailscale first (see the HTTPS row)".into(),
                        ..Default::default()
                    };
                    if crate::phone_tls::funnel_status(&home) != st {
                        crate::phone_tls::save_funnel_status(&home, &st);
                    }
                }
                (_, false) => {
                    if let Some(f) = funnel.take() {
                        f.stop();
                        crate::log::write(&home, "phone", "internet address off");
                    }
                    if let Some((a, stop)) = public_listener.take() {
                        stop.store(true, Ordering::Relaxed);
                        crate::log::write(&home, "phone", &format!("stopped listening on {a}"));
                    }
                    funnel_tried = None;
                    if let Ok(mut u) = ctx.public_url.lock() {
                        *u = None;
                    }
                    if crate::phone_tls::funnel_status(&home) != Default::default() {
                        crate::phone_tls::save_funnel_status(&home, &Default::default());
                    }
                }
                _ => {}
            }
            active.retain(|a, stop| {
                let keep = want.contains(a);
                if !keep {
                    stop.store(true, Ordering::Relaxed);
                    crate::log::write(&home, "phone", &format!("stopped listening on {a}"));
                }
                keep
            });
            for a in want {
                if active.contains_key(&a) {
                    continue;
                }
                let stop = Arc::new(AtomicBool::new(false));
                match listen(a, ctx.clone(), stop.clone(), false) {
                    Ok(()) => {
                        crate::log::write(&home, "phone", &format!("listening on {a}"));
                        active.insert(a, stop);
                        failing.remove(&a);
                    }
                    // just restarted: the run before lets go of the port within a moment
                    Err(_) if born.elapsed() < Duration::from_secs(6) && me > 1 => {}
                    Err(e) => {
                        let why = format!("{e:#}");
                        if failing.get(&a) != Some(&why) {
                            crate::log::write(
                                &home,
                                "phone",
                                &format!("{why} (trying again every few seconds)"),
                            );
                            failing.insert(a, why);
                        }
                    }
                }
            }
            // settings are read again often, so turning the page on (or off) takes effect at once
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_reads_its_section_past_newer_settings() {
        let on =
            "[settings]\nfrom_a_newer_one = 1\n[settings.phone]\nenabled = true\nport = 7001\n";
        let phone = own_section(on).expect("its own section");
        assert!(phone.enabled);
        assert_eq!(phone.port, 7001);
        // something unknown in the section itself may limit who gets in
        assert!(own_section("[settings.phone]\nenabled = true\nonly_me = true\n").is_none());
        assert!(own_section("not toml [").is_none());
    }

    struct Fake {
        typed: Mutex<Vec<(String, Vec<u8>, bool)>>,
    }

    impl Consoles for Fake {
        fn list(&self) -> Vec<Listed> {
            vec![
                Listed {
                    target: "demo/claude".into(),
                    exit: None,
                    quiet_ms: 9000,
                    age_ms: 1,
                    shown: false,
                },
                Listed {
                    target: "demo/busy".into(),
                    exit: None,
                    quiet_ms: 100,
                    age_ms: 1,
                    shown: false,
                },
                Listed {
                    target: "demo/done".into(),
                    exit: Some(0),
                    quiet_ms: 99999,
                    age_ms: 1,
                    shown: false,
                },
            ]
        }
        fn text(&self, target: &str, _lines: u32) -> Option<String> {
            (target == "demo/claude").then(|| "hello\nworld\n".to_string())
        }
        fn input(&self, target: &str, data: &[u8], paste: bool) -> std::result::Result<(), String> {
            if target != "demo/claude" {
                return Err(format!("no console {target}"));
            }
            self.typed
                .lock()
                .unwrap()
                .push((target.into(), data.to_vec(), paste));
            Ok(())
        }
        fn restart(&self, target: &str) -> std::result::Result<(), String> {
            if target != "demo/done" {
                return Err(format!("cannot restart {target}"));
            }
            self.typed
                .lock()
                .unwrap()
                .push((format!("restart {target}"), Vec::new(), false));
            Ok(())
        }
    }

    fn setup(tag: &str) -> (PathBuf, Arc<Fake>, Ctx) {
        let home =
            std::env::temp_dir().join(format!("agentdeck-phone-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let fake = Arc::new(Fake {
            typed: Mutex::new(Vec::new()),
        });
        let ctx = Ctx::new(home.clone(), fake.clone());
        (home, fake, ctx)
    }

    fn req(method: &str, path: &str, token: Option<&str>, body: &str) -> Req {
        let (p, q) = path.split_once('?').unwrap_or((path, ""));
        let mut headers = HashMap::new();
        if let Some(t) = token {
            headers.insert("authorization".to_string(), format!("Bearer {t}"));
        }
        Req {
            method: method.into(),
            path: p.into(),
            query: parse_query(q),
            headers,
            body: body.as_bytes().to_vec(),
            public: false,
        }
    }

    fn body(r: &Resp) -> serde_json::Value {
        serde_json::from_slice(&r.2).unwrap_or_default()
    }

    const IP: IpAddr = IpAddr::V4(Ipv4Addr::new(100, 64, 0, 9));

    #[test]
    fn pairing_gives_a_token_once() {
        let (home, _f, _c) = setup("pair");
        let code = new_pairing_code(&home).unwrap();
        assert_eq!(code.len(), 20);
        assert!(redeem(&home, "wrong", "x").is_none());
        let token = redeem(&home, &code, "My phone").expect("the right code works");
        assert_eq!(token.len(), 64);
        assert!(redeem(&home, &code, "again").is_none(), "a code works once");
        assert!(authorize(&home, &token).is_some());
        assert!(authorize(&home, "nope").is_none());
        // only a hash is kept
        let stored = std::fs::read_to_string(phones_path(&home)).unwrap();
        assert!(!stored.contains(&token));
        assert!(stored.contains("My phone"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_old_code_does_not_work() {
        let (home, _f, _c) = setup("old");
        let code = new_pairing_code(&home).unwrap();
        let p = Pairing {
            hash: sha(&code),
            short_hash: String::new(),
            expires: now() - 1,
        };
        write_atomic(&pairing_path(&home), &serde_json::to_string(&p).unwrap()).unwrap();
        assert!(redeem(&home, &code, "x").is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn revoking_locks_a_phone_out() {
        let (home, _f, _c) = setup("revoke");
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "p").unwrap();
        let id = list(&home)[0].id.clone();
        assert!(revoke(&home, &id));
        assert!(authorize(&home, &token).is_none());
        assert!(!revoke(&home, &id));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_console_streams_live_to_a_paired_phone() {
        let (home, _f, ctx) = setup("stream");
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "p").unwrap();
        // the route: a paired phone and a console that exists
        let r = handle(
            &ctx,
            &req("GET", "/api/stream?target=demo/claude", Some(&token), ""),
            IP,
        );
        assert_eq!((r.0, r.1), (200, STREAM));
        let r = handle(
            &ctx,
            &req("GET", "/api/stream?target=demo/nope", Some(&token), ""),
            IP,
        );
        assert_eq!(r.0, 404);
        let r = handle(
            &ctx,
            &req("GET", "/api/stream?target=demo/claude", None, ""),
            IP,
        );
        assert_eq!(r.0, 401);
        // over a real connection: headers with no length, then the console as a JSON line
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        ctx.phone.lock().unwrap().enabled = true;
        let ctx = Arc::new(ctx);
        let c2 = ctx.clone();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            serve_conn(&c2, s, false);
        });
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            s,
            "GET /api/stream?target=demo/claude HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n"
        )
        .unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        while !String::from_utf8_lossy(&got).contains("world") {
            let n = std::io::Read::read(&mut s, &mut buf).unwrap();
            assert!(n > 0, "closed early: {}", String::from_utf8_lossy(&got));
            got.extend_from_slice(&buf[..n]);
        }
        let text = String::from_utf8_lossy(&got);
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(
            !head.to_ascii_lowercase().contains("content-length"),
            "{head}"
        );
        let first: serde_json::Value = serde_json::from_str(body.lines().next().unwrap()).unwrap();
        assert_eq!(first["text"], "hello\nworld\n");
        assert_eq!(first["state"], "quiet");
        // the page switched off: the open screen is closed, not left running
        ctx.phone.lock().unwrap().enabled = false;
        let mut rest = Vec::new();
        std::io::Read::read_to_end(&mut s, &mut rest).expect("the stream ends");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_picture_needs_a_png_and_a_console_that_takes_it() {
        let (home, _f, ctx) = setup("paste");
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "p").unwrap();
        let mut r = req("POST", "/api/paste?target=demo/claude", Some(&token), "");
        r.body = b"GIF89a....".to_vec();
        assert_eq!(handle(&ctx, &r, IP).0, 400, "only PNG");
        r.body = b"\x89PNG\r\n\x1a\nrest".to_vec();
        // the fake consoles can't take pictures: a clear error, not a crash
        let out = handle(&ctx, &r, IP);
        assert_eq!(out.0, 400);
        assert!(body(&out)["error"].as_str().unwrap().contains("picture"));
        r.headers.clear();
        assert_eq!(handle(&ctx, &r, IP).0, 401);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn only_a_paired_phone_may_send_a_big_body() {
        let send = |head: &str, len: usize, big: bool| {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let head = format!("{head}Content-Length: {len}\r\n\r\n");
            std::thread::spawn(move || {
                let mut c = TcpStream::connect(addr).unwrap();
                let _ = c.write_all(head.as_bytes());
                let _ = c.write_all(&vec![b'x'; len]);
            });
            let (mut s, _) = l.accept().unwrap();
            read_request(&mut s, |_, _| big).map(|r| r.body.len())
        };
        let post = "POST /api/paste HTTP/1.1\r\n";
        assert_eq!(send(post, 200 * 1024, true), Ok(200 * 1024));
        assert_eq!(send(post, 200 * 1024, false), Err("body too large"));
        assert_eq!(send(post, 1024, false), Ok(1024));
    }

    #[test]
    fn the_api_needs_a_token() {
        let (home, _f, ctx) = setup("auth");
        assert_eq!(handle(&ctx, &req("GET", "/", None, ""), IP).0, 200);
        assert_eq!(
            handle(&ctx, &req("GET", "/api/consoles", None, ""), IP).0,
            401
        );
        assert_eq!(
            handle(&ctx, &req("GET", "/api/consoles", Some("bad"), ""), IP).0,
            401
        );
        assert_eq!(
            handle(&ctx, &req("POST", "/api/send", None, "{}"), IP).0,
            401
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn list_read_and_type() {
        let (home, fake, ctx) = setup("api");
        let code = new_pairing_code(&home).unwrap();
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/pair",
                None,
                &format!(r#"{{"code":"{code}","name":"P"}}"#),
            ),
            IP,
        );
        assert_eq!(r.0, 200);
        let token = body(&r)["token"].as_str().unwrap().to_string();
        let t = Some(token.as_str());

        let r = handle(&ctx, &req("GET", "/api/consoles", t, ""), IP);
        assert_eq!(r.0, 200);
        let v = body(&r);
        let states: Vec<_> = v["consoles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["target"].as_str().unwrap(), c["state"].as_str().unwrap()))
            .collect();
        assert_eq!(
            states,
            vec![
                ("demo/busy", "working"),
                ("demo/claude", "quiet"),
                ("demo/done", "ended")
            ]
        );

        let r = handle(
            &ctx,
            &req("GET", "/api/read?target=demo%2Fclaude&lines=5", t, ""),
            IP,
        );
        assert_eq!(body(&r)["text"], "hello\nworld\n");
        assert_eq!(
            handle(&ctx, &req("GET", "/api/read?target=nope", t, ""), IP).0,
            404
        );

        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/send",
                t,
                r#"{"target":"demo/claude","text":"yes","enter":true}"#,
            ),
            IP,
        );
        assert_eq!(r.0, 200);
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/send",
                t,
                r#"{"target":"demo/claude","key":"esc"}"#,
            ),
            IP,
        );
        assert_eq!(r.0, 200);
        assert_eq!(
            handle(
                &ctx,
                &req(
                    "POST",
                    "/api/send",
                    t,
                    r#"{"target":"demo/claude","key":"nope"}"#
                ),
                IP
            )
            .0,
            400
        );
        assert_eq!(
            handle(
                &ctx,
                &req("POST", "/api/send", t, r#"{"target":"x/y","text":"a"}"#),
                IP
            )
            .0,
            404
        );
        let typed = fake.typed.lock().unwrap();
        assert_eq!(typed[0].1, b"yes\r");
        assert_eq!(typed[1].1, b"\x1b");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn restarting_a_console() {
        let (home, fake, ctx) = setup("restart");
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "p").unwrap();
        let t = Some(token.as_str());
        assert_eq!(
            handle(
                &ctx,
                &req("POST", "/api/restart", None, r#"{"target":"demo/done"}"#),
                IP
            )
            .0,
            401,
            "needs a paired phone"
        );
        let r = handle(
            &ctx,
            &req("POST", "/api/restart", t, r#"{"target":"demo/done"}"#),
            IP,
        );
        assert_eq!(r.0, 200);
        let r = handle(
            &ctx,
            &req("POST", "/api/restart", t, r#"{"target":"nope/x"}"#),
            IP,
        );
        assert_eq!(r.0, 400);
        assert!(body(&r)["error"].as_str().unwrap().contains("nope/x"));
        assert_eq!(fake.typed.lock().unwrap()[0].0, "restart demo/done");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn wrong_tries_lock_an_address_out() {
        let (home, _f, ctx) = setup("lock");
        for _ in 0..FAILS {
            assert_eq!(
                handle(&ctx, &req("GET", "/api/consoles", Some("bad"), ""), IP).0,
                401
            );
        }
        assert_eq!(
            handle(&ctx, &req("GET", "/api/consoles", Some("bad"), ""), IP).0,
            429
        );
        // another address is not affected
        let other = IpAddr::V4(Ipv4Addr::new(100, 64, 0, 10));
        assert_eq!(
            handle(&ctx, &req("GET", "/api/consoles", Some("bad"), ""), other).0,
            401
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn wrong_pairing_codes_burn_the_code() {
        let (home, _f, ctx) = setup("burn");
        let code = new_pairing_code(&home).unwrap();
        for _ in 0..PAIR_TRIES {
            let r = handle(
                &ctx,
                &req("POST", "/api/pair", None, r#"{"code":"0000","name":"x"}"#),
                IP,
            );
            assert_eq!(r.0, 401);
        }
        // the real code no longer works: it was thrown away
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/pair",
                None,
                &format!(r#"{{"code":"{code}","name":"x"}}"#),
            ),
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 11)),
        );
        assert_eq!(r.0, 401);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn address_ranges() {
        assert!(is_tailscale(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale(Ipv4Addr::new(100, 127, 255, 255)));
        assert!(!is_tailscale(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_tailscale(Ipv4Addr::new(192, 168, 1, 5)));
        assert!(is_private(Ipv4Addr::new(192, 168, 1, 5)));
        assert!(!is_private(Ipv4Addr::new(8, 8, 8, 8)));
        let p = Phone {
            bind: vec!["127.0.0.1".into(), "junk".into()],
            ..Phone::default()
        };
        assert_eq!(addresses(&p), vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]);
    }

    #[test]
    fn the_keys_of_the_phone_keyboard() {
        assert_eq!(key_bytes("esc"), Some(&b"\x1b"[..]));
        assert_eq!(key_bytes("f1"), Some(&b"\x1bOP"[..]));
        assert_eq!(key_bytes("f10"), Some(&b"\x1b[21~"[..]));
        assert_eq!(key_bytes("pgdn"), Some(&b"\x1b[6~"[..]));
        assert_eq!(key_bytes("del"), Some(&b"\x1b[3~"[..]));
        for n in 1..=12 {
            assert!(key_bytes(&format!("f{n}")).is_some(), "f{n}");
        }
        assert_eq!(key_bytes("f13"), None);
    }

    #[test]
    fn the_page_can_be_installed_on_a_home_screen() {
        let (home, _f, ctx) = setup("install");
        // no login needed for any of it
        let m = handle(&ctx, &req("GET", "/manifest.webmanifest", None, ""), IP);
        assert_eq!((m.0, m.1), (200, "application/manifest+json"));
        let v = body(&m);
        assert_eq!(
            (v["display"].as_str(), v["start_url"].as_str()),
            (Some("standalone"), Some("/"))
        );
        for path in ["/apple-touch-icon.png", "/icon-192.png", "/icon-512.png"] {
            let r = handle(&ctx, &req("GET", path, None, ""), IP);
            assert_eq!((r.0, r.1), (200, "image/png"), "{path}");
            assert_eq!(&r.2[..8], b"\x89PNG\r\n\x1a\n", "{path} is a PNG");
        }
        // the page points at them
        for want in [
            "rel=\"manifest\"",
            "apple-touch-icon",
            "apple-mobile-web-app-capable",
        ] {
            assert!(PAGE.contains(want), "the page has {want}");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_code_used_by_two_requests_at_once_pairs_exactly_one_phone() {
        let (home, _f, _c) = setup("race");
        let code = new_pairing_code(&home).unwrap();
        let tokens: Vec<Option<String>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..8)
                .map(|i| {
                    let (h, c) = (home.clone(), code.clone());
                    s.spawn(move || redeem(&h, &c, &format!("phone {i}")))
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let ok: Vec<&String> = tokens.iter().flatten().collect();
        assert_eq!(ok.len(), 1, "one request wins the code");
        // and its login is the one that is kept
        assert_eq!(list(&home).len(), 1);
        assert!(authorize(&home, ok[0]).is_some());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn asking_with_a_used_code_does_not_lock_the_phone_out() {
        let (home, _f, ctx) = setup("used");
        let code = new_pairing_code(&home).unwrap();
        let ask = |c: &str| {
            handle(
                &ctx,
                &req(
                    "POST",
                    "/api/pair",
                    None,
                    &format!(r#"{{"code":"{c}","name":"p"}}"#),
                ),
                IP,
            )
        };
        assert_eq!(ask(&code).0, 200, "the right code pairs");
        // the page asks again, many times, with the used code
        for _ in 0..(FAILS + 5) {
            let r = ask(&code);
            assert_eq!(r.0, 401, "refused, but not locked out");
        }
        // a new code from the PC still works from the same address
        let code2 = new_pairing_code(&home).unwrap();
        assert_eq!(ask(&code2).0, 200);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn pairing_another_phone_keeps_the_ones_already_paired() {
        let (home, _f, _c) = setup("several");
        let mut tokens = Vec::new();
        for i in 0..4 {
            let p = new_pairing(&home).unwrap();
            // alternately by QR code and by the six digits
            let how = if i % 2 == 0 { p.code } else { p.short };
            tokens.push(redeem(&home, &how, &format!("phone {i}")).unwrap());
        }
        assert_eq!(list(&home).len(), 4, "every phone is still there");
        for t in &tokens {
            assert!(authorize(&home, t).is_some(), "and every login still works");
        }
        // pairing again from a restart of the process (a new Ctx) does not start a new list either
        let _ctx = Ctx::new(home.clone(), _f.clone());
        let p = new_pairing(&home).unwrap();
        redeem(&home, &p.short, "phone 4").unwrap();
        assert_eq!(list(&home).len(), 5);
        let _ = std::fs::remove_dir_all(&home);
    }

    fn body_of(r: &Resp) -> serde_json::Value {
        serde_json::from_slice(&r.2).unwrap()
    }

    #[test]
    fn a_revoked_phone_cannot_come_back_through_its_transfer_code() {
        let (home, _f, ctx) = setup("revoked-transfer");
        let p = new_pairing(&home).unwrap();
        let token = redeem(&home, &p.short, "phone").unwrap();
        let r = handle(&ctx, &req("POST", "/api/transfer", Some(&token), "{}"), IP);
        let code = body_of(&r)["code"].as_str().unwrap().to_string();
        let id = authorize(&home, &token).unwrap();
        assert!(revoke(&home, &id));
        // the code in an old address pairs nothing now
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/pair",
                None,
                &format!(r#"{{"code":"{code}","name":"x"}}"#),
            ),
            IP,
        );
        assert_ne!(r.0, 200);
        assert!(list(&home).is_empty());
    }

    #[test]
    fn using_the_internet_address_does_not_keep_a_phone_fresh() {
        let (home, _f, _ctx) = setup("public-idle");
        let p = new_pairing(&home).unwrap();
        let token = redeem(&home, &p.short, "phone").unwrap();
        let hour_ago = now() - 3600;
        let mut v = list(&home);
        v[0].last_seen = hour_ago;
        save(&home, &v).unwrap();
        assert!(matches!(authorize_public(&home, &token), Public::Ok(..)));
        // still the old time: only home / Tailscale use moves it
        assert_eq!(list(&home)[0].last_seen, hour_ago);
    }

    #[test]
    fn a_transfer_code_logs_a_home_screen_copy_in_once() {
        let (home, _f, ctx) = setup("transfer");
        let p = new_pairing(&home).unwrap();
        let token = redeem(&home, &p.short, "phone").unwrap();
        // the paired phone asks for a code
        let r = handle(&ctx, &req("POST", "/api/transfer", Some(&token), "{}"), IP);
        assert_eq!(r.0, 200);
        let code = body_of(&r)["code"].as_str().unwrap().to_string();
        assert!(code.len() >= 16 && code.chars().all(|c| c.is_ascii_hexdigit()));
        // the copy trades it for a login of its own, a new entry in the list
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/pair",
                None,
                &format!(r#"{{"code":"{code}","name":"copy"}}"#),
            ),
            IP,
        );
        assert_eq!(r.0, 200);
        let copy = body_of(&r)["token"].as_str().unwrap().to_string();
        assert_ne!(copy, token, "its own login, not the phone's");
        assert!(authorize(&home, &copy).is_some());
        assert_eq!(list(&home).len(), 2);
        // used up: the same code from the address the icon saved does nothing
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/pair",
                None,
                &format!(r#"{{"code":"{code}","name":"again"}}"#),
            ),
            IP,
        );
        assert_eq!(r.0, 401);
        assert_eq!(list(&home).len(), 2);
        // the phone's login is untouched, and the copy can be revoked on its own
        assert!(authorize(&home, &token).is_some());
        let copy_id = authorize(&home, &copy).unwrap();
        assert!(revoke(&home, &copy_id));
        assert!(authorize(&home, &copy).is_none());
        assert!(authorize(&home, &token).is_some());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn only_the_page_and_its_icons_may_be_kept_by_the_phone() {
        let r = |status, ty: &'static str| Resp(status, ty, Vec::new());
        assert_eq!(cache_control(&r(200, "text/html")), "max-age=604800");
        assert_eq!(cache_control(&r(200, "image/png")), "max-age=604800");
        assert_eq!(
            cache_control(&r(200, "application/json")),
            "no-store",
            "the API is never kept"
        );
        assert_eq!(cache_control(&r(401, "application/json")), "no-store");
        assert_eq!(
            cache_control(&r(404, "text/html")),
            "no-store",
            "an error page is not kept"
        );
    }

    #[test]
    fn the_page_and_the_ping_carry_the_same_version() {
        let (home, _f, ctx) = setup("version");
        let v = page_version();
        assert!(
            !v.contains(env!("CARGO_PKG_VERSION")),
            "AgentDeck's version isn't told to anyone"
        );
        let page = String::from_utf8(handle(&ctx, &req("GET", "/", None, ""), IP).2).unwrap();
        assert!(
            page.contains(&format!("name=\"ad-version\" content=\"{v}\"")),
            "the page says its version"
        );
        assert!(!page.contains("__VERSION__"));
        let r = handle(&ctx, &req("GET", "/api/ping", None, ""), IP);
        assert_eq!(body(&r)["version"].as_str(), Some(v.as_str()));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn apple_phones_get_the_page_without_the_manifest() {
        let (home, _f, ctx) = setup("nomanifest");
        let get = |ua: &str| {
            let mut r = req("GET", "/", None, "");
            r.headers.insert("user-agent".into(), ua.into());
            String::from_utf8(handle(&ctx, &r, IP).2).unwrap()
        };
        let link = "<link rel=\"manifest\"";
        assert!(PAGE.contains(link), "the page has it");
        for ua in [
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1",
            "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/17.0 Safari/605.1.15",
        ] {
            assert!(!get(ua).contains(link), "{ua}");
            assert!(get(ua).contains("apple-touch-icon"), "the rest of the page is there");
        }
        assert!(
            get("Mozilla/5.0 (Linux; Android 14; Pixel 8) Chrome/120 Mobile Safari/537.36")
                .contains(link)
        );
        assert!(get("").contains(link));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_page_opens_with_a_transfer_code_in_the_address() {
        // a Home Screen copy starts at /?t=<code>#t=<code>: the page is served as usual
        let (home, _f, ctx) = setup("transferpage");
        let r = handle(&ctx, &req("GET", "/?t=0123456789abcdef0123", None, ""), IP);
        assert_eq!(r.0, 200);
        assert!(r.1.starts_with("text/html"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_transfer_code_needs_a_login_and_runs_out() {
        let (home, _f, ctx) = setup("transfer2");
        // no login, or a wrong one: no code
        assert_eq!(
            handle(&ctx, &req("POST", "/api/transfer", None, "{}"), IP).0,
            401
        );
        assert_eq!(
            handle(&ctx, &req("POST", "/api/transfer", Some("nope"), "{}"), IP).0,
            401
        );
        assert!(read_transfers(&home).is_empty());
        // an expired one does not work
        let code = new_transfer(&home, None).unwrap();
        let mut v = read_transfers(&home);
        v[0].expires = now() - 1;
        // (read_transfers drops old ones, so write it back the way it would be left on disk)
        write_transfers(&home, &v).unwrap();
        assert!(redeem_checked(&home, &code, "x").is_err());
        assert!(list(&home).is_empty());
        // a transfer code is not a way into a PC with no phones: it is only one more code
        assert!(redeem_checked(&home, "0123456789abcdef0123", "x").is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn six_digits_pair_a_phone_that_cannot_scan() {
        let (home, _f, _c) = setup("short");
        let p = new_pairing(&home).unwrap();
        assert_eq!(p.short.len(), 6);
        assert!(p.short.chars().all(|c| c.is_ascii_digit()));
        // typed as people type it: with a space or a dash in the middle
        let spaced = format!("{} {}", &p.short[..3], &p.short[3..]);
        let token = redeem(&home, &spaced, "Home Screen").expect("the digits pair");
        assert!(authorize(&home, &token).is_some());
        // it works once, like the long code
        assert!(redeem(&home, &p.short, "again").is_none());
        assert!(redeem(&home, &p.code, "again").is_none());

        // the long code still works, and the digits are not guessable from letters
        let p = new_pairing(&home).unwrap();
        assert!(redeem(&home, &p.code, "QR").is_some());
        let p = new_pairing(&home).unwrap();
        assert!(redeem(&home, &format!("{}abc", p.short), "x").is_none());
        assert!(redeem(&home, "12345", "x").is_none(), "too short");
        assert!(
            redeem(&home, &format!("{}7", p.short), "x").is_none(),
            "too long"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn wrong_digits_burn_the_pairing_after_five_tries() {
        let (home, _f, ctx) = setup("digits");
        let p = new_pairing(&home).unwrap();
        let wrong = if p.short == "000000" {
            "000001"
        } else {
            "000000"
        };
        for _ in 0..PAIR_TRIES {
            let r = handle(
                &ctx,
                &req(
                    "POST",
                    "/api/pair",
                    None,
                    &format!(r#"{{"code":"{wrong}","name":"x"}}"#),
                ),
                IP,
            );
            assert_eq!(r.0, 401);
        }
        // the right digits no longer work: the pairing was thrown away
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/pair",
                None,
                &format!(r#"{{"code":"{}","name":"x"}}"#, p.short),
            ),
            IpAddr::V4(Ipv4Addr::new(100, 64, 0, 12)),
        );
        assert_eq!(r.0, 401);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_phone_is_told_both_addresses() {
        let (home, _f, ctx) = setup("conn");
        *ctx.addrs.lock().unwrap() = vec![
            "100.64.0.1:7878".parse().unwrap(),
            "192.168.1.10:7878".parse().unwrap(),
        ];
        // "are you there?" needs no login
        let r = handle(&ctx, &req("GET", "/api/ping", None, ""), IP);
        assert_eq!((r.0, body(&r)["ok"].as_bool()), (200, Some(true)));
        // it says which PC it is: an address that went to another device answers differently
        let id = body(&r)["id"].as_str().unwrap().to_string();
        assert_eq!(id.len(), 16);
        assert_eq!(id, ctx.id);
        // the same PC keeps its id (a restart), another PC has another one
        let again = Ctx::new(home.clone(), ctx.api.clone());
        assert_eq!(again.id, id);
        let elsewhere =
            std::env::temp_dir().join(format!("agentdeck-phone-conn2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&elsewhere);
        let other = Ctx::new(elsewhere.clone(), ctx.api.clone());
        assert_ne!(other.id, id);
        let _ = std::fs::remove_dir_all(&elsewhere);
        // the list is for paired phones only
        assert_eq!(
            handle(&ctx, &req("GET", "/api/connection", None, ""), IP).0,
            401
        );
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "p").unwrap();
        let r = handle(&ctx, &req("GET", "/api/connection", Some(&token), ""), IP);
        assert_eq!(r.0, 200);
        let v = body(&r);
        assert_eq!(
            v["id"].as_str(),
            Some(id.as_str()),
            "the list says which PC it is from"
        );
        let got: Vec<(&str, &str)> = v["addresses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (a["kind"].as_str().unwrap(), a["url"].as_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("tailscale", "http://100.64.0.1:7878"),
                ("lan", "http://192.168.1.10:7878")
            ]
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_page_may_call_only_the_pcs_own_other_address() {
        let (home, _f, ctx) = setup("cors");
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let other = "100.64.0.9:7878";
        *ctx.addrs.lock().unwrap() = vec![addr, other.parse().unwrap()];
        let ok_origin = format!("http://{other}");
        assert!(ctx.allowed_origin(&ok_origin));
        assert!(!ctx.allowed_origin("http://evil.example"));
        assert!(!ctx.allowed_origin("http://100.64.0.9:9999"));

        let ctx = Arc::new(ctx);
        let ask = |request: String| -> String {
            let (c2, l2) = (ctx.clone(), l.try_clone().unwrap());
            let th = std::thread::spawn(move || {
                let (s, _) = l2.accept().unwrap();
                serve_conn(&c2, s, false);
            });
            let mut cl = TcpStream::connect(addr).unwrap();
            cl.write_all(request.as_bytes()).unwrap();
            let mut out = String::new();
            cl.read_to_string(&mut out).unwrap();
            th.join().unwrap();
            out
        };
        // the browser's question before such a call
        let out = ask(format!(
            "OPTIONS /api/consoles HTTP/1.1\r\nHost: x\r\nOrigin: {ok_origin}\r\nAccess-Control-Request-Method: GET\r\n\r\n"
        ));
        assert!(out.starts_with("HTTP/1.1 204"), "{out}");
        assert!(out.contains(&format!("Access-Control-Allow-Origin: {ok_origin}")));
        assert!(out.contains("Access-Control-Allow-Headers: authorization"));
        let out = ask(
            "OPTIONS /api/consoles HTTP/1.1\r\nHost: x\r\nOrigin: http://evil.example\r\n\r\n"
                .to_string(),
        );
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
        assert!(!out.contains("Access-Control-Allow-Origin"));
        // the call itself: the header is on the answer, and the page may connect to that address
        let out = ask(format!(
            "GET /api/ping HTTP/1.1\r\nHost: x\r\nOrigin: {ok_origin}\r\n\r\n"
        ));
        assert!(out.starts_with("HTTP/1.1 200"));
        assert!(out.contains(&format!("Access-Control-Allow-Origin: {ok_origin}")));
        assert!(out.contains(&format!("connect-src 'self' http://{addr} http://{other}")));
        // a stranger gets the answer without the permission
        let out = ask(
            "GET /api/ping HTTP/1.1\r\nHost: x\r\nOrigin: http://evil.example\r\n\r\n".to_string(),
        );
        assert!(!out.contains("Access-Control-Allow-Origin"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn query_decoding() {
        let q = parse_query("target=demo%2Fclaude&lines=5&x=a+b");
        assert_eq!(q["target"], "demo/claude");
        assert_eq!(q["lines"], "5");
        assert_eq!(q["x"], "a b");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn a_qr_code_is_square() {
        let m = qr("http://100.64.0.1:7878/#pair=abc").unwrap();
        assert!(m.len() >= 21);
        assert!(m.iter().all(|r| r.len() == m.len()));
    }

    #[test]
    fn https_on_the_tailscale_link_only() {
        let p = Phone {
            bind: vec!["100.64.0.1".into(), "192.168.1.10".into()],
            port: 7899,
            ..Default::default()
        };
        assert_eq!(
            pairing_urls(&p, "abc", Some("pc.tail1.ts.net")),
            vec![
                "https://pc.tail1.ts.net:7899/#pair=abc".to_string(),
                "http://192.168.1.10:7899/#pair=abc".to_string(),
            ]
        );
        assert_eq!(
            pairing_urls(&p, "abc", None)[0],
            "http://100.64.0.1:7899/#pair=abc"
        );
        assert!(looks_like_tls(0x16));
        assert!(!looks_like_tls(b'G'));
    }

    #[test]
    fn service_worker_is_served_and_allowed() {
        let (_home, _fake, ctx) = setup("sw");
        let r = handle(&ctx, &req("GET", "/sw.js", None, ""), IP);
        assert_eq!((r.0, r.1), (200, "text/javascript"));
        assert_eq!(cache_control(&r), "no-store");
        let mut out = Vec::new();
        write_response(&mut out, &r, None, &[]);
        assert!(String::from_utf8_lossy(&out).contains("worker-src 'self'"));
    }

    fn public(mut r: Req) -> Req {
        r.public = true;
        r
    }

    #[test]
    fn the_internet_address_never_pairs() {
        let (home, _f, ctx) = setup("pub-pair");
        let code = new_pairing_code(&home).unwrap();
        let body = format!(r#"{{"code":"{code}","name":"x"}}"#);
        let r = handle(&ctx, &public(req("POST", "/api/pair", None, &body)), IP);
        assert_eq!(r.0, 403);
        // the code is still good at home
        let t = body_of(&handle(&ctx, &req("POST", "/api/pair", None, &body), IP));
        let token = t["token"].as_str().unwrap().to_string();
        // a transfer code, made by a phone that is logged in, does work there (once)
        let tr = body_of(&handle(
            &ctx,
            &req("POST", "/api/transfer", Some(&token), ""),
            IP,
        ));
        let tcode = tr["code"].as_str().unwrap().to_string();
        let tb = format!(r#"{{"code":"{tcode}","name":"x (internet)"}}"#);
        assert_eq!(
            handle(&ctx, &public(req("POST", "/api/pair", None, &tb)), IP).0,
            200
        );
        assert_eq!(
            handle(&ctx, &public(req("POST", "/api/pair", None, &tb)), IP).0,
            403
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_internet_address_for_paired_phones() {
        let (home, fake, ctx) = setup("pub-use");
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "Pixel").unwrap();
        let t = Some(token.as_str());
        assert_eq!(
            handle(&ctx, &public(req("GET", "/api/consoles", t, "")), IP).0,
            200
        );
        let seen = std::fs::read_to_string(phone_seen_path(&home)).unwrap();
        assert!(
            seen.contains("Pixel") && seen.contains("public"),
            "the window is told"
        );
        let send = || {
            public(req(
                "POST",
                "/api/send",
                t,
                r#"{"target":"demo/claude","text":"hi"}"#,
            ))
        };
        assert_eq!(handle(&ctx, &send(), IP).0, 200);
        ctx.phone.lock().unwrap().public_read_only = true;
        assert_eq!(handle(&ctx, &send(), IP).0, 403, "watch only");
        assert_eq!(
            handle(&ctx, &public(req("GET", "/api/consoles", t, "")), IP).0,
            200
        );
        assert_eq!(fake.typed.lock().unwrap().len(), 1);
        // unused for two weeks: refused there, still fine at home
        let mut v = list(&home);
        v[0].last_seen = now() - PUBLIC_IDLE - 60;
        save(&home, &v).unwrap();
        assert_eq!(
            handle(&ctx, &public(req("GET", "/api/consoles", t, "")), IP).0,
            401
        );
        assert_eq!(handle(&ctx, &req("GET", "/api/consoles", t, ""), IP).0, 200);
        assert_eq!(
            handle(&ctx, &public(req("GET", "/api/consoles", t, "")), IP).0,
            200
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    fn from_caller(mut r: Req, ip: &str) -> Req {
        r.public = true;
        // what the caller sent first, then the address Tailscale adds
        r.headers
            .insert("x-forwarded-for".into(), format!("6.6.6.6, {ip}"));
        r
    }

    #[test]
    fn the_internet_address_limits_each_caller_and_all_of_them() {
        let (home, _f, ctx) = setup("pub-fails");
        let code = new_pairing_code(&home).unwrap();
        let token = redeem(&home, &code, "Pixel").unwrap();
        let bad = |ip: &str| from_caller(req("GET", "/api/consoles", Some("bad"), ""), ip);
        let good = |ip: &str| from_caller(req("GET", "/api/consoles", Some(&token), ""), ip);
        for _ in 0..PUBLIC_FAILS {
            assert_eq!(handle(&ctx, &bad("203.0.113.5"), IP).0, 401);
        }
        assert_eq!(
            handle(&ctx, &good("203.0.113.5"), IP).0,
            429,
            "that caller waits"
        );
        assert_eq!(
            handle(&ctx, &good("198.51.100.7"), IP).0,
            200,
            "others don't"
        );
        // callers that keep changing their address hit the ceiling for everyone
        for i in 0..PUBLIC_FAILS_ALL {
            let _ = handle(&ctx, &bad(&format!("10.9.{}.{}", i / 200, i % 200)), IP);
        }
        assert_eq!(handle(&ctx, &good("198.51.100.7"), IP).0, 429);
        // at home it isn't
        assert_eq!(
            handle(&ctx, &req("GET", "/api/consoles", Some(&token), ""), IP).0,
            200
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_big_upload_does_not_count_as_a_use() {
        let (home, _f, _ctx) = setup("no-touch");
        let token = redeem(&home, &new_pairing_code(&home).unwrap(), "Pixel").unwrap();
        let mut v = list(&home);
        v[0].last_seen = 1;
        save(&home, &v).unwrap();
        assert!(is_paired(&home, &token));
        assert!(!is_paired(&home, "nope"));
        assert_eq!(list(&home)[0].last_seen, 1, "still as old as it was");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_carried_over_login_belongs_to_its_phone() {
        let (home, _f, ctx) = setup("carry");
        let token = redeem(&home, &new_pairing_code(&home).unwrap(), "Pixel").unwrap();
        let mut v = list(&home);
        v[0].last_seen = now() - 3600;
        save(&home, &v).unwrap();
        let tr = body_of(&handle(
            &ctx,
            &req("POST", "/api/transfer", Some(&token), ""),
            IP,
        ));
        let code = tr["code"].as_str().unwrap().to_string();
        // it asks for another phone's name: it gets its own phone's
        let b = format!(r#"{{"code":"{code}","name":"Boss laptop"}}"#);
        assert_eq!(
            handle(&ctx, &public(req("POST", "/api/pair", None, &b)), IP).0,
            200
        );
        let v = list(&home);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].name, "Pixel (copy)");
        assert_eq!(v[1].from.as_deref(), Some(v[0].id.as_str()));
        assert_eq!(v[1].last_seen, v[0].last_seen, "it keeps the phone's age");
        // revoking the phone revokes what was carried over from it
        assert!(revoke(&home, &v[0].id.clone()));
        assert!(list(&home).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn watch_only_makes_no_logins_either() {
        let (home, _f, ctx) = setup("ro-transfer");
        let token = redeem(&home, &new_pairing_code(&home).unwrap(), "Pixel").unwrap();
        ctx.phone.lock().unwrap().public_read_only = true;
        let r = handle(
            &ctx,
            &public(req("POST", "/api/transfer", Some(&token), "")),
            IP,
        );
        assert_eq!(r.0, 403);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn push_subscriptions_belong_to_their_phone() {
        let (home, _f, ctx) = setup("push-sub");
        let token = redeem(&home, &new_pairing_code(&home).unwrap(), "Pixel").unwrap();
        let t = Some(token.as_str());
        let key = format!("B{}", "A".repeat(86)); // 65 bytes, starting with 4
        let sub = |ep: &str| {
            format!(
                r#"{{"endpoint":"{ep}","keys":{{"p256dh":"{key}","auth":"AAAAAAAAAAAAAAAAAAAAAA"}}}}"#
            )
        };
        // only the push services
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/push/subscribe",
                t,
                &sub("https://127.0.0.1/x"),
            ),
            IP,
        );
        assert_eq!(r.0, 400);
        let r = handle(
            &ctx,
            &req(
                "POST",
                "/api/push/subscribe",
                t,
                &sub("https://web.push.apple.com/abc"),
            ),
            IP,
        );
        assert_eq!(r.0, 200);
        assert_eq!(crate::push::list(&home).len(), 1);
        assert!(body(&handle(&ctx, &req("GET", "/api/push/key", t, ""), IP))["key"].is_string());
        // not without a login
        assert_eq!(
            handle(&ctx, &req("GET", "/api/push/key", None, ""), IP).0,
            401
        );
        // revoking the phone drops it
        let id = list(&home)[0].id.clone();
        assert!(revoke(&home, &id));
        assert!(crate::push::list(&home).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_page_learns_the_last_notification() {
        let (home, _f, ctx) = setup("push-last");
        let token = redeem(&home, &new_pairing_code(&home).unwrap(), "Pixel").unwrap();
        let t = Some(token.as_str());
        let j = body(&handle(&ctx, &req("GET", "/api/push/last", t, ""), IP));
        assert_eq!(j["target"], "", "nothing sent yet");
        let id = list(&home)[0].id.clone();
        std::fs::write(
            home.join("state").join("push-last.json"),
            format!(
                r#"{{"{id}":{{"target":"demo/claude","at":{}}}}}"#,
                now() - 5
            ),
        )
        .unwrap();
        let j = body(&handle(&ctx, &req("GET", "/api/push/last", t, ""), IP));
        assert_eq!(j["target"], "demo/claude");
        assert!(j["age"].as_u64().unwrap() < 60);
        assert_eq!(
            handle(&ctx, &req("GET", "/api/push/last", None, ""), IP).0,
            401
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
