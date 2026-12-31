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
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Browser {
    /// "demo/docs" (a browser pane), "demo/page-1" (a temporary tab), "headless-1"…
    pub id: String,
    /// A tab of the window, or a headless browser (saved as "tab" / "headless").
    pub kind: BrowserKind,
    /// The DevTools port, on this PC only (127.0.0.1).
    pub port: u16,
    /// The headless browser's process (to stop it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// A tab's space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// Where it is and what the page is called (tabs; as last seen by the window).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Recorded in every page, from its first line: console messages, errors, and the page's own
/// requests (fetch / XMLHttpRequest), for `log` and `network`. Runs once per page.
pub const CAPTURE_JS: &str = r#"(() => {
  if (window.__agentdeck) return;
  const A = window.__agentdeck = { log: [], net: [] };
  const keep = (arr, x) => { arr.push(x); if (arr.length > 500) arr.shift(); };
  const str = (v) => { try { if (typeof v === 'string') return v; if (v instanceof Error) return v.stack || String(v); return JSON.stringify(v); } catch (_) { return String(v); } };
  for (const level of ['log', 'info', 'warn', 'error', 'debug']) {
    const orig = console[level];
    console[level] = function (...args) {
      keep(A.log, { t: Date.now(), level, text: args.map(str).join(' ').slice(0, 4000) });
      return orig.apply(this, args);
    };
  }
  addEventListener('error', (e) => {
    if (e.target && e.target !== window && (e.target.src || e.target.href)) {
      keep(A.log, { t: Date.now(), level: 'error', text: 'failed to load ' + (e.target.src || e.target.href) });
    } else {
      keep(A.log, { t: Date.now(), level: 'error', text: (e.message || 'error') + (e.filename ? ' at ' + e.filename + ':' + e.lineno : '') });
    }
  }, true);
  addEventListener('unhandledrejection', (e) => keep(A.log, { t: Date.now(), level: 'error', text: 'unhandled promise rejection: ' + str(e.reason) }));
  const f = window.fetch;
  if (f) window.fetch = function (input, init) {
    const url = typeof input === 'string' ? input : (input && input.url) || String(input);
    const method = (init && init.method) || (input && input.method) || 'GET';
    const t0 = Date.now();
    return f.apply(this, arguments).then(
      (r) => { keep(A.net, { t: t0, kind: 'fetch', method, url, status: r.status, ms: Date.now() - t0 }); return r; },
      (e) => { keep(A.net, { t: t0, kind: 'fetch', method, url, error: String(e), ms: Date.now() - t0 }); throw e; });
  };
  const X = XMLHttpRequest.prototype, open = X.open, send = X.send;
  X.open = function (m, u) { this.__ad = { method: m, url: String(u) }; return open.apply(this, arguments); };
  X.send = function () {
    const i = this.__ad || {}, t0 = Date.now();
    this.addEventListener('loadend', () => keep(A.net, { t: t0, kind: 'xhr', method: i.method, url: i.url, status: this.status, error: this.status ? undefined : 'failed', ms: Date.now() - t0 }));
    return send.apply(this, arguments);
  };
})();"#;

/// What a tab inside AgentDeck runs in each page: its name (to find its page among the
/// browser's) and the recording.
pub fn tab_init_js(id: &str) -> String {
    format!(
        "window.__agentdeckTab = {};\n{CAPTURE_JS}",
        serde_json::to_string(id).unwrap_or_default()
    )
}

/// What was typed (an address bar, an agent's url) as an address: `http://` for this PC and
/// addresses by number, `https://` for names, a search when it isn't an address.
pub fn address_of(typed: &str) -> String {
    let t = typed.trim();
    if t.is_empty() {
        return "about:blank".into();
    }
    // a `data:` address carries its own page (the comma tells it from a search for "data: …")
    let data = t.starts_with("data:") && t.contains(',');
    if t.contains("://") || t.starts_with("about:") || t.starts_with("file:") || data {
        return t.to_string();
    }
    // a file on this PC (C:\\…, \\\\server\\…, /c/…): its file:/// address
    if let Some(u) = file_url(t) {
        return u;
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    // this PC, and addresses by number (a LAN device, a dev server): plain http, as typed
    let bare = host.split(':').next().unwrap_or("");
    let local = host.starts_with("localhost")
        || host.starts_with("[::1]")
        || bare.parse::<std::net::Ipv4Addr>().is_ok();
    if local {
        return format!("http://{t}");
    }
    if !t.contains(' ') && host.contains('.') {
        return format!("https://{t}");
    }
    let q: String = t
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".into(),
            b => format!("%{b:02X}"),
        })
        .collect();
    format!("https://duckduckgo.com/?q={q}")
}

/// A path on this PC as a `file:///` address (None when `t` isn't a path to something there).
pub fn file_url(t: &str) -> Option<String> {
    let b = t.as_bytes();
    let drive = b.len() > 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/');
    let unc = t.starts_with("\\\\");
    // Linux and macOS: a full path starts at the root
    let root = !cfg!(windows) && t.starts_with('/');
    if !drive && !unc && !root {
        return None;
    }
    let path = std::path::Path::new(t);
    if !path.exists() {
        return None;
    }
    let full = std::fs::canonicalize(path).ok()?;
    let mut s = full.to_string_lossy().replace('\\', "/");
    // canonicalize gives \\?\C:\… or \\?\UNC\server\…
    if let Some(rest) = s.strip_prefix("//?/UNC/") {
        s = format!("//{rest}");
    } else if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let enc: String = s
        .bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                (c as char).to_string()
            }
            c => format!("%{c:02X}"),
        })
        .collect();
    Some(if enc.starts_with("//") {
        format!("file:{enc}")
    } else if enc.starts_with('/') {
        format!("file://{enc}")
    } else {
        format!("file:///{enc}")
    })
}

/// What a browser is.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BrowserKind {
    /// Shown in the AgentDeck window (WebView2).
    #[default]
    Tab,
    /// A headless Edge started for an agent.
    Headless,
}

impl std::fmt::Display for BrowserKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // pad: lists line it up with {:<9}
        f.pad(match self {
            BrowserKind::Tab => "tab",
            BrowserKind::Headless => "headless",
        })
    }
}

/// The browsers file: `state/browsers.json`.
pub fn registry_path(home: &Path) -> PathBuf {
    home.join("state").join("browsers.json")
}

/// The browsers file as it is, without checking anything (cheap: the window writes it often).
pub fn browsers_listed(home: &Path) -> Vec<Browser> {
    std::fs::read(registry_path(home))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn browsers(home: &Path) -> Vec<Browser> {
    let list = browsers_listed(home);
    // headless browsers that are gone (closed by hand, a reboot) are forgotten; tabs are the
    // window's to list
    let alive = |b: &Browser| {
        b.kind == BrowserKind::Tab
            || std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], b.port)),
                Duration::from_millis(300),
            )
            .is_ok()
    };
    let (keep, gone): (Vec<Browser>, Vec<Browser>) = list.into_iter().partition(alive);
    if !gone.is_empty() {
        let _ = save_browsers(home, &keep);
        for b in &gone {
            remove_profile(home, &b.id);
        }
    }
    keep
}

pub fn save_browsers(home: &Path, list: &[Browser]) -> Result<()> {
    let p = registry_path(home);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    // whole or not at all: a reader never sees half a list (and drops the rest)
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(list)?)?;
    std::fs::rename(&tmp, &p)?;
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
    /// The page of a browser AgentDeck knows: a tab's own page, or a headless browser's first.
    pub fn of(b: &Browser) -> Result<Page> {
        // Linux's web tabs are WebKit pages: no DevTools to drive them through
        if b.kind == BrowserKind::Tab && !cfg!(windows) {
            bail!("browser tabs in the window can't be driven on this system: open a headless browser (without `space`)");
        }
        if b.kind != BrowserKind::Tab {
            let mut p = Page::first(b.port)?;
            // the recording, from the next page on and in this one from now
            let _ = p.call(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({ "source": CAPTURE_JS }),
            );
            let _ = p.eval(CAPTURE_JS);
            return Ok(p);
        }
        // the tabs share one browser: each page says which tab it is
        for t in targets(b.port)?.into_iter().filter(|t| !t.ws.is_empty()) {
            if t.url.starts_with("devtools://") {
                continue;
            }
            let Ok(mut p) = Page::connect(&t.ws) else {
                continue;
            };
            if p.eval("window.__agentdeckTab")
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                == Some(b.id.clone())
            {
                return Ok(p);
            }
        }
        bail!("the tab {} has no page yet (is it still loading?)", b.id)
    }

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
        let r = self.call("Page.navigate", json!({ "url": url }))?;
        if let Some(e) = r["errorText"].as_str() {
            bail!("couldn't open {url}: {e}");
        }
        self.wait_loaded(20);
        Ok(())
    }

    /// Wait (up to `secs`) until the page has loaded.
    pub fn wait_loaded(&mut self, secs: u64) {
        let until = Instant::now() + Duration::from_secs(secs);
        std::thread::sleep(Duration::from_millis(200));
        while Instant::now() < until {
            if self
                .eval("document.readyState")
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                == Some("complete".into())
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    /// Back or forward in the page's history.
    pub fn history(&mut self, back: bool) -> Result<()> {
        self.eval(if back {
            "history.back()"
        } else {
            "history.forward()"
        })?;
        self.wait_loaded(10);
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

    /// Find an element by CSS selector or, failing that, by the text it shows (a button's or a
    /// link's words, a field's label or placeholder); scrolled into view. Its middle on the page,
    /// and what it is.
    fn find(&mut self, what: &str) -> Result<(f64, f64, String)> {
        let q = serde_json::to_string(what)?;
        let js = format!(
            r#"(() => {{
  const q = {q};
  let e = null;
  try {{ e = document.querySelector(q); }} catch (_) {{}}
  if (!e) {{
    const want = q.trim().toLowerCase();
    const seen = (el) => {{ const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden'; }};
    const words = (el) => (el.innerText || el.value || el.getAttribute('aria-label') || el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('alt') || '').trim().toLowerCase();
    const all = [...document.querySelectorAll('a,button,input,textarea,select,summary,label,[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[onclick],[contenteditable=true]')].filter(seen);
    e = all.find((el) => words(el) === want) || all.find((el) => words(el).includes(want));
    if (e && e.tagName === 'LABEL' && e.control) e = e.control;
  }}
  if (!e) return null;
  e.scrollIntoView({{ block: 'center', inline: 'center' }});
  const r = e.getBoundingClientRect();
  const name = (e.innerText || e.value || e.getAttribute('aria-label') || e.getAttribute('placeholder') || '').trim().slice(0, 60);
  return {{ x: r.left + r.width / 2, y: r.top + r.height / 2, what: e.tagName.toLowerCase() + (name ? ' "' + name + '"' : '') }};
}})()"#
        );
        let v = self.eval(&js)?;
        if v.is_null() {
            bail!("nothing on the page matches {what}");
        }
        Ok((
            v["x"].as_f64().unwrap_or(0.0),
            v["y"].as_f64().unwrap_or(0.0),
            v["what"].as_str().unwrap_or("").to_string(),
        ))
    }

    /// Click an element (a CSS selector or the words it shows) with the mouse, as a person
    /// would; waits for a page it opens. Says what was clicked.
    pub fn click(&mut self, what: &str) -> Result<String> {
        let (x, y, name) = self.find(what)?;
        let before = self.eval("location.href").unwrap_or_default();
        for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            self.call(
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1 }),
            )?;
        }
        // a link: wait for the next page (the recording goes on there too)
        std::thread::sleep(Duration::from_millis(300));
        if self.eval("location.href").unwrap_or_default() != before {
            self.wait_loaded(15);
        }
        Ok(name)
    }

    /// Type text into an element (a CSS selector or the words it shows), as if typed. `clear`
    /// empties it first; `submit` presses Enter after.
    pub fn type_into(
        &mut self,
        what: &str,
        text: &str,
        clear: bool,
        submit: bool,
    ) -> Result<String> {
        let (x, y, name) = self.find(what)?;
        for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
            self.call(
                "Input.dispatchMouseEvent",
                json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1 }),
            )?;
        }
        if clear {
            self.eval(
                "(() => { const e = document.activeElement; if (!e) return; if ('value' in e) { e.select && e.select(); } else { document.execCommand('selectAll'); } })()",
            )?;
            self.press("Delete")?;
        }
        self.call("Input.insertText", json!({ "text": text }))?;
        if submit {
            let before = self.eval("location.href").unwrap_or_default();
            self.press("Enter")?;
            std::thread::sleep(Duration::from_millis(300));
            if self.eval("location.href").unwrap_or_default() != before {
                self.wait_loaded(15);
            }
        }
        Ok(name)
    }

    /// Press a key in the page: "Enter", "Tab", "Escape", "ArrowDown", "a", with modifiers
    /// like "Control+a" or "Shift+Tab".
    pub fn press(&mut self, combo: &str) -> Result<()> {
        let mut mods = 0;
        let mut key = combo;
        let parts: Vec<&str> = combo.split('+').collect();
        if parts.len() > 1 && !combo.ends_with("++") {
            for m in &parts[..parts.len() - 1] {
                mods |= match m.to_ascii_lowercase().as_str() {
                    "alt" => 1,
                    "control" | "ctrl" => 2,
                    "meta" | "cmd" | "win" => 4,
                    "shift" => 8,
                    _ => bail!("unknown modifier {m} (Control, Shift, Alt, Meta)"),
                };
            }
            key = parts[parts.len() - 1];
        }
        let (code, vk, text): (String, i64, Option<String>) = match key {
            "Enter" => ("Enter".into(), 13, Some("\r".into())),
            "Tab" => ("Tab".into(), 9, None),
            "Escape" | "Esc" => ("Escape".into(), 27, None),
            "Backspace" => ("Backspace".into(), 8, None),
            "Delete" => ("Delete".into(), 46, None),
            "Space" | " " => ("Space".into(), 32, Some(" ".into())),
            "ArrowUp" => ("ArrowUp".into(), 38, None),
            "ArrowDown" => ("ArrowDown".into(), 40, None),
            "ArrowLeft" => ("ArrowLeft".into(), 37, None),
            "ArrowRight" => ("ArrowRight".into(), 39, None),
            "PageUp" => ("PageUp".into(), 33, None),
            "PageDown" => ("PageDown".into(), 34, None),
            "Home" => ("Home".into(), 36, None),
            "End" => ("End".into(), 35, None),
            k if k.chars().count() == 1 => {
                let c = k.chars().next().unwrap_or(' ');
                let up = c.to_ascii_uppercase();
                // letters and digits have their own key codes; other characters (punctuation,
                // accents) only their text: their character codes are other keys' codes ("'" is
                // 39, ArrowRight; "." is 46, Delete)
                let (code, vk) = if c.is_ascii_alphabetic() {
                    (format!("Key{up}"), up as i64)
                } else if c.is_ascii_digit() {
                    (format!("Digit{c}"), c as i64)
                } else {
                    (String::new(), 0)
                };
                (code, vk, (mods & 2 == 0).then(|| k.to_string()))
            }
            k => bail!("unknown key {k}"),
        };
        let key_name = match key {
            "Esc" => "Escape",
            "Space" => " ",
            k => k,
        };
        let mut down = json!({ "type": if text.is_some() { "keyDown" } else { "rawKeyDown" }, "key": key_name, "code": code, "windowsVirtualKeyCode": vk, "modifiers": mods });
        if let Some(t) = &text {
            down["text"] = json!(t);
        }
        self.call("Input.dispatchKeyEvent", down)?;
        self.call(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyUp", "key": key_name, "code": code, "windowsVirtualKeyCode": vk, "modifiers": mods }),
        )?;
        Ok(())
    }

    /// Scroll the page by `dy` pixels (down is positive), or to an element.
    pub fn scroll(&mut self, dy: Option<f64>, to: Option<&str>) -> Result<()> {
        if let Some(w) = to {
            self.find(w)?;
        } else {
            self.eval(&format!("window.scrollBy(0, {})", dy.unwrap_or(600.0)))?;
        }
        Ok(())
    }

    /// Wait until an element (a CSS selector or the words it shows) or a text is on the page.
    pub fn wait_for(&mut self, what: &str, secs: u64) -> Result<()> {
        let q = serde_json::to_string(what)?;
        let js = format!(
            "(() => {{ const q = {q}; try {{ if (document.querySelector(q)) return true; }} catch (_) {{}} return !!document.body && document.body.innerText.toLowerCase().includes(q.toLowerCase()); }})()"
        );
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            if self.eval(&js).ok() == Some(Value::Bool(true)) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        bail!("{what} didn't show up in {secs} s")
    }

    /// What can be clicked or filled on the page, each with a selector that finds it again
    /// (the elements get a `data-agentdeck` number).
    pub fn elements(&mut self) -> Result<Value> {
        self.eval(
            r#"(() => {
  const seen = (el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden'; };
  const all = [...document.querySelectorAll('a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[contenteditable=true]')].filter(seen);
  return all.slice(0, 300).map((e, i) => {
    e.setAttribute('data-agentdeck', String(i + 1));
    const o = { n: i + 1, tag: e.tagName.toLowerCase(), selector: '[data-agentdeck="' + (i + 1) + '"]' };
    const t = (e.innerText || e.getAttribute('aria-label') || e.getAttribute('placeholder') || e.getAttribute('title') || e.value || '').trim().replace(/\s+/g, ' ').slice(0, 80);
    if (t) o.text = t;
    if (e.type && e.tagName !== 'BUTTON') o.type = e.type;
    if (e.href) o.href = e.href;
    if (e.disabled) o.disabled = true;
    return o;
  });
})()"#,
        )
    }

    /// The console messages and errors recorded in the page (newest last); `clear` forgets them.
    pub fn log(&mut self, clear: bool) -> Result<Value> {
        self.eval(&format!(
            "(() => {{ const a = window.__agentdeck; if (!a) return []; const l = a.log.slice(); if ({clear}) a.log.length = 0; return l; }})()"
        ))
    }

    /// The page's requests: what it loaded (with status, where the browser tells) and its own
    /// fetch / XMLHttpRequest calls, failures included.
    pub fn network(&mut self, clear: bool) -> Result<Value> {
        self.eval(&format!(
            r#"(() => {{
  const nav = performance.getEntriesByType('navigation').map((e) => ({{ kind: 'page', url: e.name, status: e.responseStatus, ms: Math.round(e.duration) }}));
  const res = performance.getEntriesByType('resource').map((e) => ({{ kind: e.initiatorType, url: e.name, status: e.responseStatus || undefined, ms: Math.round(e.duration), bytes: e.transferSize || undefined }}));
  const a = window.__agentdeck;
  const own = a ? a.net.slice() : [];
  if ({clear}) {{ performance.clearResourceTimings(); if (a) a.net.length = 0; }}
  return {{ loaded: nav.concat(res).slice(-300), calls: own }};
}})()"#
        ))
    }

    /// A PNG of what the page shows (`full`: the whole page, not only what fits).
    pub fn screenshot_png(&mut self, full: bool) -> Result<Vec<u8>> {
        let mut params = json!({ "format": "png" });
        if full {
            let m = self.call("Page.getLayoutMetrics", json!({}))?;
            let size = &m["cssContentSize"];
            let (w, h) = (
                size["width"].as_f64().unwrap_or(1280.0),
                size["height"].as_f64().unwrap_or(900.0).min(16000.0),
            );
            params = json!({ "format": "png", "captureBeyondViewport": true,
                "clip": { "x": 0, "y": 0, "width": w, "height": h, "scale": 1 } });
        }
        let r = self.call("Page.captureScreenshot", params)?;
        let data = r["data"].as_str().context("no picture from the browser")?;
        use base64::Engine;
        Ok(base64::engine::general_purpose::STANDARD.decode(data)?)
    }

    pub fn screenshot(&mut self, out: &Path, full: bool) -> Result<()> {
        let png = self.screenshot_png(full)?;
        std::fs::write(out, png)?;
        Ok(())
    }
}

/// The browser called `id` (`agentdeck browser list` names them).
pub fn find(home: &Path, id: &str) -> Result<Browser> {
    browsers(home)
        .into_iter()
        .find(|b| b.id == id)
        .with_context(|| format!("no browser {id} (the list: `agentdeck browser list`)"))
}

/// Start a headless browser (named "headless-N"), at `url` if given.
pub fn open_headless(home: &Path, url: Option<&str>) -> Result<Browser> {
    let list = browsers(home);
    let id = (1..)
        .map(|n| format!("headless-{n}"))
        .find(|id| !list.iter().any(|b| &b.id == id))
        .unwrap_or_default();
    let mut b = start_headless(home, &id)?;
    if let Some(u) = url {
        let went = Page::of(&b).and_then(|mut p| {
            p.navigate(&address_of(u))?;
            Ok(p.eval("location.href")
                .ok()
                .and_then(|v| v.as_str().map(String::from)))
        });
        match went {
            Ok(at) => b.url = at,
            // never left running unlisted
            Err(e) => {
                if let Some(pid) = b.pid {
                    kill_tree(pid);
                }
                remove_profile(home, &id);
                return Err(e);
            }
        }
    }
    // read again: another one may have been added meanwhile
    let mut list = browsers(home);
    list.push(b.clone());
    save_browsers(home, &list)?;
    Ok(b)
}

/// The space of the console this program (an agent or its tools) runs in, when AgentDeck started it
/// (`AGENTDECK_CONSOLE` = space/pane): its browser tools keep to that space's tabs.
pub fn own_space() -> Option<String> {
    std::env::var("AGENTDECK_CONSOLE")
        .ok()
        .and_then(|c| c.split_once('/').map(|(s, _)| s.to_string()))
        .filter(|s| !s.is_empty())
}

/// A tab of another space is the person's or another agent's: not this agent's to drive.
pub fn tab_allowed(b: &Browser) -> anyhow::Result<()> {
    match (own_space(), b.space.as_deref()) {
        (Some(own), Some(space)) if b.kind == BrowserKind::Tab && own != space => {
            anyhow::bail!(
                "{} is a tab of the space '{space}'; this agent works in '{own}' (open its own with browser_open)",
                b.id
            )
        }
        _ => Ok(()),
    }
}

/// A free name for a temporary tab the window is asked to open in `space` ("space/page-N";
/// browser panes of the config are "space/<pane id>").
pub fn free_tab_id(home: &Path, space: &str) -> String {
    free_tab_id_as(home, space, "page")
}

/// A temporary tab: one that shows a file (`space/view-N`, from show_image) or a browser opened
/// from "+" (`space/tmpweb-N`). Never a pane of the config, not reopened at the next start, gone
/// when closed.
pub fn is_viewer(id: &str) -> bool {
    id.split_once('/').is_some_and(|(_, p)| {
        p.strip_prefix("view-")
            .or_else(|| p.strip_prefix("tmpweb-"))
            .is_some_and(|n| n.parse::<u32>().is_ok())
    })
}

/// Claim `id` for a moment: another caller choosing at the same time (its request not in the
/// window yet) skips it. A claim older than 30 s is free again.
fn claim(home: &Path, id: &str) -> bool {
    let dir = home.join("state").join("tab-claims");
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join(id.replace('/', "~"));
    let open = || {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&f)
    };
    if open().is_ok() {
        return true;
    }
    let stale = std::fs::metadata(&f)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > Duration::from_secs(30));
    stale && std::fs::remove_file(&f).is_ok() && open().is_ok()
}

/// A free tab id `space/<prefix>-N`, claimed so a call at the same moment gets another.
pub fn free_tab_id_as(home: &Path, space: &str, prefix: &str) -> String {
    let list = browsers_listed(home);
    // not the name of a pane of the space either (a browser pane whose tab is closed)
    let panes: Vec<String> = crate::store::Home::found_at(home)
        .load()
        .ok()
        .and_then(|c| {
            c.space(space)
                .map(|s| s.panes.iter().map(|p| p.id.clone()).collect())
        })
        .unwrap_or_default();
    (1..)
        .map(|n| (n, format!("{space}/{prefix}-{n}")))
        .find(|(n, id)| {
            !list.iter().any(|b| &b.id == id)
                && !panes.contains(&format!("{prefix}-{n}"))
                && claim(home, id)
        })
        .map(|(_, id)| id)
        .unwrap_or_default()
}

/// Wait (up to `secs`) until the window lists the tab `id` and its page answers.
pub fn wait_for_tab(home: &Path, id: &str, secs: u64) -> Result<Browser> {
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if let Some(b) = browsers(home).into_iter().find(|b| b.id == id) {
            // (off Windows the window's tabs have no DevTools: listed is all there is)
            if !cfg!(windows) {
                return Ok(b);
            }
            if let Ok(mut p) = Page::of(&b) {
                p.wait_loaded(15);
                return Ok(b);
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bail!("the AgentDeck window didn't open the tab {id} (is the window open?)")
}

/// End a headless Edge and the processes it started (Edge runs as several), if that id is
/// still Edge: taskkill /T would follow reused ids into unrelated programs.
fn kill_tree(pid: u32) {
    if cfg!(windows) {
        crate::live::kill_program_tree(pid, "msedge.exe");
        return;
    }
    // Linux and macOS: whichever Chromium-family browser was started (its process name)
    for name in BROWSER_PROCESSES {
        if crate::live::kill_program_tree(pid, name) > 0 {
            return;
        }
    }
}

/// Process names of the browsers `edge_exe` finds off Windows.
const BROWSER_PROCESSES: &[&str] = &[
    "msedge",
    "microsoft-edge",
    "chrome",
    "google-chrome",
    "chromium",
    "chromium-browser",
    "Microsoft Edge",
    "Google Chrome",
    "Chromium",
];

/// Stop a headless browser and forget it, its profile folder too. (Tabs are closed by the
/// window.)
pub fn close_headless(home: &Path, id: &str) -> Result<()> {
    let b = find(home, id)?;
    if b.kind == BrowserKind::Tab {
        bail!("{id} is a tab: the window closes it");
    }
    if let Some(pid) = b.pid {
        kill_tree(pid);
    }
    let list: Vec<Browser> = browsers(home).into_iter().filter(|x| x.id != id).collect();
    save_browsers(home, &list)?;
    remove_profile(home, id);
    Ok(())
}

/// A headless browser's own profile folder (`state/browsers/<id>`), once it is closed. Only a
/// plain "headless-N" name, never the tabs' shared profile.
fn remove_profile(home: &Path, id: &str) {
    let plain = id
        .strip_prefix("headless-")
        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
    if !plain {
        return;
    }
    let dir = home.join("state").join("browsers").join(id);
    // Edge lets go of its files a moment after it ends
    for _ in 0..10 {
        if !dir.exists() || std::fs::remove_dir_all(&dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Where Edge is installed (every Windows 10/11 PC has it). On Linux and macOS: Edge, Chrome
/// or Chromium, whichever is there (they all speak the same DevTools protocol).
pub fn edge_exe() -> Option<PathBuf> {
    if !cfg!(windows) {
        const MAC: &[&str] = &[
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ];
        if let Some(p) = MAC.iter().map(PathBuf::from).find(|p| p.is_file()) {
            return Some(p);
        }
        return [
            "microsoft-edge",
            "microsoft-edge-stable",
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
        ]
        .iter()
        .find_map(|n| crate::launch::which(n, Path::new("/")));
    }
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
    let exe = edge_exe().context(if cfg!(windows) {
        "Microsoft Edge wasn't found on this PC"
    } else {
        "no Edge, Chrome or Chromium found on this computer (install one for agents' browser)"
    })?;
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
    // our own input and output must not pass to Edge: it outlives this program, and whoever
    // reads our output (a pipe, an agent talking to the MCP server) would wait for it
    #[cfg(windows)]
    crate::console::keep_std_handles();
    // its own log lines go nowhere (they'd mix with what an agent reads)
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(crate::util::CREATE_NO_WINDOW);
    }
    let mut child = c.spawn().context("starting Edge")?;
    // Edge writes the port it took to DevToolsActivePort
    let until = Instant::now() + Duration::from_secs(15);
    while Instant::now() < until {
        if let Some(port) = std::fs::read_to_string(&port_file)
            .ok()
            .and_then(|t| t.lines().next().and_then(|l| l.trim().parse::<u16>().ok()))
        {
            return Ok(Browser {
                id: id.to_string(),
                kind: BrowserKind::Headless,
                port,
                pid: Some(child.id()),
                ..Browser::default()
            });
        }
        // it gave up on its own (a bad profile, a policy): say so now
        if let Ok(Some(st)) = child.try_wait() {
            bail!("Edge ended before its DevTools answered ({st})");
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    // never left running unlisted (nothing could close it then)
    kill_tree(child.id());
    let _ = child.wait();
    bail!("Edge started but its DevTools didn't answer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browsers_file_keeps_tabs_and_headless_browsers() {
        let dir = std::env::temp_dir().join(format!("agentdeck-cdp-test-{}", std::process::id()));
        // a headless browser is kept while something answers at its port; a gone one is dropped
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_port = live.local_addr().unwrap().port();
        let list = vec![
            Browser {
                id: "demo/web-1".into(),
                kind: BrowserKind::Tab,
                port: 9333,
                space: Some("demo".into()),
                url: Some("https://example.com/".into()),
                ..Browser::default()
            },
            Browser {
                id: "headless-1".into(),
                kind: BrowserKind::Headless,
                port: live_port,
                pid: Some(42),
                ..Browser::default()
            },
        ];
        save_browsers(&dir, &list).unwrap();
        assert_eq!(browsers(&dir), list);
        drop(live);
        assert_eq!(browsers(&dir), list[..1].to_vec());
        let _ = std::fs::remove_file(registry_path(&dir));
    }

    #[test]
    fn viewer_tabs_are_named_apart_and_ids_are_claimed() {
        assert!(is_viewer("api/view-3") && is_viewer("api/tmpweb-1"));
        assert!(!is_viewer("api/page-3") && !is_viewer("api/view-notes") && !is_viewer("view-1"));
        let home = std::env::temp_dir().join(format!("agentdeck-claims-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // two callers at the same moment: two ids
        let a = free_tab_id_as(&home, "api", "view");
        let b = free_tab_id_as(&home, "api", "view");
        assert_eq!(a, "api/view-1");
        assert_eq!(b, "api/view-2");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_path_on_this_pc_becomes_a_file_address() {
        let dir = std::env::temp_dir().join(format!("agentdeck file url {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("shot 1.png");
        std::fs::write(&f, b"x").unwrap();
        let u = address_of(&f.display().to_string());
        assert!(u.starts_with("file:///"), "{u}");
        assert!(u.ends_with("/shot%201.png"), "{u}");
        // not a path that exists: not a file address
        assert!(file_url("C:\\no such\\thing.png").is_none());
        let _ = std::fs::remove_file(&f);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn a_tab_names_itself_in_its_pages() {
        let js = tab_init_js("demo/web-\"1");
        assert!(js.starts_with("window.__agentdeckTab = \"demo/web-\\\"1\";"));
        assert!(js.contains("__agentdeck = { log: [], net: [] }"));
    }
}
