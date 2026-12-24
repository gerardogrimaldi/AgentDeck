//! Browsers agents can drive: the Chrome DevTools Protocol (CDP) of a Chromium browser, either a
//! browser tab inside AgentDeck (WebView2, the Edge engine) or a headless Edge started here.
//! The same protocol Playwright, Puppeteer and Chrome DevTools MCP speak, so those can connect to
//! the same browsers too.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// A browser AgentDeck knows: where its DevTools listen, and what it is.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Browser {
    /// "tab-1", "headless-1"…
    pub id: String,
    /// "tab" (shown in AgentDeck) or "headless".
    pub kind: String,
    /// The DevTools port, on this PC only (127.0.0.1).
    pub port: u16,
    /// The headless browser's process (to stop it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

/// The browsers file: `state/browsers.json`.
pub fn registry_path(home: &Path) -> PathBuf {
    home.join("state").join("browsers.json")
}

pub fn browsers(home: &Path) -> Vec<Browser> {
    std::fs::read(registry_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_browsers(home: &Path, list: &[Browser]) -> Result<()> {
    let p = registry_path(home);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&p, serde_json::to_vec_pretty(list)?)?;
    Ok(())
}

/// A page (tab) of a browser, as its DevTools list it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Target {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub url: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    pub ws: String,
}

/// The pages of the browser at `port`.
pub fn targets(port: u16) -> Result<Vec<Target>> {
    let body = ureq::get(&format!("http://127.0.0.1:{port}/json/list"))
        .call()
        .with_context(|| format!("no browser DevTools at 127.0.0.1:{port}"))?
        .into_body()
        .read_to_string()?;
    let all: Vec<Target> = serde_json::from_str(&body)?;
    Ok(all.into_iter().filter(|t| t.kind == "page").collect())
}

/// A connection to one page.
pub struct Page {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
}

impl Page {
    /// The browser's first page (a tab browser has one).
    pub fn first(port: u16) -> Result<Page> {
        // not the browser's own pages (edge://, chrome://: sign-in, sync…)
        let t = targets(port)?
            .into_iter()
            .find(|t| {
                !t.ws.is_empty() && !t.url.starts_with("edge://") && !t.url.starts_with("chrome://")
            })
            .context("the browser has no page")?;
        Page::connect(&t.ws)
    }

    pub fn connect(ws_url: &str) -> Result<Page> {
        let (ws, _) = tungstenite::connect(ws_url).context("connecting to the page's DevTools")?;
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
        }
        Ok(Page { ws, next: 1 })
    }

    /// Send a DevTools command and wait for its answer (events in between are skipped).
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        let msg = json!({ "id": id, "method": method, "params": params });
        self.ws.send(Message::text(msg.to_string()))?;
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            if Instant::now() > until {
                bail!("{method}: no answer from the browser");
            }
            let m = self.ws.read().context("reading from the browser")?;
            let Message::Text(t) = m else { continue };
            let v: Value = serde_json::from_str(t.as_str())?;
            if v["id"].as_u64() == Some(id) {
                if let Some(e) = v.get("error") {
                    bail!("{method}: {}", e["message"].as_str().unwrap_or("failed"));
                }
                return Ok(v["result"].clone());
            }
        }
    }

    /// Run JavaScript in the page and give back its value (promises are awaited).
    pub fn eval(&mut self, js: &str) -> Result<Value> {
        let r = self.call(
            "Runtime.evaluate",
            json!({ "expression": js, "returnByValue": true, "awaitPromise": true }),
        )?;
        if let Some(e) = r.get("exceptionDetails") {
            bail!(
                "the page's script failed: {}",
                e["exception"]["description"]
                    .as_str()
                    .or(e["text"].as_str())
                    .unwrap_or("error")
            );
        }
        Ok(r["result"]["value"].clone())
    }

    /// Go to `url` and wait until the page has loaded (or 20 seconds).
    pub fn navigate(&mut self, url: &str) -> Result<()> {
        self.call("Page.navigate", json!({ "url": url }))?;
        let until = Instant::now() + Duration::from_secs(20);
        std::thread::sleep(Duration::from_millis(200));
        while Instant::now() < until {
            if self
                .eval("document.readyState")
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                == Some("complete".into())
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(())
    }

    /// The page as text: its title, address and visible text.
    pub fn text(&mut self) -> Result<String> {
        let v = self.eval(
            "JSON.stringify({ title: document.title, url: location.href, text: document.body ? document.body.innerText : '' })",
        )?;
        let o: Value = serde_json::from_str(v.as_str().unwrap_or("{}"))?;
        Ok(format!(
            "{}\n{}\n\n{}",
            o["title"].as_str().unwrap_or(""),
            o["url"].as_str().unwrap_or(""),
            o["text"].as_str().unwrap_or("")
        ))
    }

    /// Click the first element matching a CSS selector (scrolled into view first).
    pub fn click(&mut self, selector: &str) -> Result<()> {
        let sel = serde_json::to_string(selector)?;
        let ok = self.eval(&format!(
            "(() => {{ const e = document.querySelector({sel}); if (!e) return false; e.scrollIntoView({{block:'center'}}); e.click(); return true; }})()"
        ))?;
        if ok != Value::Bool(true) {
            bail!("nothing on the page matches {selector}");
        }
        Ok(())
    }

    /// Type text into the first element matching a CSS selector (as if typed: input events).
    pub fn type_into(&mut self, selector: &str, text: &str) -> Result<()> {
        let sel = serde_json::to_string(selector)?;
        let ok = self.eval(&format!(
            "(() => {{ const e = document.querySelector({sel}); if (!e) return false; e.focus(); return true; }})()"
        ))?;
        if ok != Value::Bool(true) {
            bail!("nothing on the page matches {selector}");
        }
        self.call("Input.insertText", json!({ "text": text }))?;
        Ok(())
    }

    /// A PNG of what the page shows, written to `out`.
    pub fn screenshot(&mut self, out: &Path) -> Result<()> {
        let r = self.call("Page.captureScreenshot", json!({ "format": "png" }))?;
        let data = r["data"].as_str().context("no picture from the browser")?;
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.decode(data)?;
        std::fs::write(out, png)?;
        Ok(())
    }
}

/// Where Edge is installed (every Windows 10/11 PC has it).
pub fn edge_exe() -> Option<PathBuf> {
    [
        std::env::var_os("ProgramFiles(x86)"),
        std::env::var_os("ProgramFiles"),
        std::env::var_os("LOCALAPPDATA"),
    ]
    .into_iter()
    .flatten()
    .map(|d| PathBuf::from(d).join(r"Microsoft\Edge\Application\msedge.exe"))
    .find(|p| p.is_file())
}

/// Start a headless Edge with its own profile (never the person's own Edge and logins), its
/// DevTools on this PC only, on a port it picks. Gives the browser once it answers.
pub fn start_headless(home: &Path, id: &str) -> Result<Browser> {
    let exe = edge_exe().context("Microsoft Edge wasn't found on this PC")?;
    let profile = home.join("state").join("browsers").join(id);
    std::fs::create_dir_all(&profile)?;
    let port_file = profile.join("DevToolsActivePort");
    let _ = std::fs::remove_file(&port_file);
    let mut c = std::process::Command::new(exe);
    c.args([
        "--headless=new",
        "--remote-debugging-port=0",
        "--remote-debugging-address=127.0.0.1",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-sync",
        "--disable-features=msEdgeSyncConsent,msEdgeSignIn,EdgeSignInPromo",
        "--window-size=1280,900",
    ])
    .arg(format!("--user-data-dir={}", profile.display()))
    .arg("about:blank");
    // its own log lines go nowhere (they'd mix with what an agent reads)
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let child = c.spawn().context("starting Edge")?;
    // Edge writes the port it took to DevToolsActivePort
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if let Some(port) = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|t| t.lines().next().and_then(|l| l.trim().parse::<u16>().ok()))
        {
            return Ok(Browser {
                id: id.to_string(),
                kind: "headless".into(),
                port,
                pid: Some(child.id()),
            });
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    bail!("Edge started but its DevTools didn't answer")
}
