//! Keeps a Claude Code pane's color and the session's own color (`/color`) the same.
//! Claude Code writes `{"type":"agent-color","agentColor":"red",…}` into the session's
//! .jsonl when `/color` is used; a [`Watch`] follows that file. The other way, the window
//! types `/color <name>` into the console (see `App::sync_claude_colors`).

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

/// Claude Code's session colors, as AgentDeck paints them.
pub const COLORS: [(&str, &str); 8] = [
    ("red", "#EF4444"),
    ("orange", "#F97316"),
    ("yellow", "#EAB308"),
    ("green", "#22C55E"),
    ("cyan", "#06B6D4"),
    ("blue", "#3B82F6"),
    ("purple", "#A855F7"),
    ("pink", "#EC4899"),
];

pub fn hex_of(name: &str) -> Option<&'static str> {
    COLORS.iter().find(|(n, _)| *n == name).map(|(_, h)| *h)
}

fn rgb(hex: &str) -> Option<(i32, i32, i32)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some((
        (v >> 16) as i32 & 255,
        (v >> 8) as i32 & 255,
        v as i32 & 255,
    ))
}

/// The Claude color closest to a `#rrggbb` color.
pub fn nearest(hex: &str) -> Option<&'static str> {
    let (r, g, b) = rgb(hex)?;
    COLORS
        .iter()
        .min_by_key(|(_, h)| {
            let (r2, g2, b2) = rgb(h).unwrap_or_default();
            // weighted like the eye: green counts most
            2 * (r - r2).pow(2) + 4 * (g - g2).pow(2) + 3 * (b - b2).pow(2)
        })
        .map(|(n, _)| *n)
}

/// Claude Code's folder name for a project: every non-alphanumeric character becomes `-`.
pub fn project_dir_name(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The color named by an `agent-color` line, if this is one.
pub fn color_in_line(line: &[u8]) -> Option<String> {
    if !line.windows(11).any(|w| w == b"agent-color") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    if v.get("type")?.as_str()? != "agent-color" {
        return None;
    }
    let c = v.get("agentColor")?.as_str()?.to_string();
    hex_of(&c).map(|_| c)
}

/// Session files followed by some pane (so two panes in one folder take different ones).
static CLAIMED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

fn claim(p: &Path) -> bool {
    CLAIMED
        .lock()
        .map(|mut c| c.insert(p.to_path_buf()))
        .unwrap_or(false)
}
fn release(p: &Path) {
    if let Ok(mut c) = CLAIMED.lock() {
        c.remove(p);
    }
}

#[derive(Default)]
struct Shared {
    /// The session's color, once known.
    color: Mutex<Option<String>>,
    /// Counts colors set while watched (not the one already in the file when found).
    changes: AtomicU64,
    /// The session file was found and read once.
    ready: AtomicBool,
    /// The session file followed now.
    file: Mutex<Option<PathBuf>>,
    /// Tokens and cost of the session so far (for the bottom bar).
    usage: Mutex<crate::usage::Tally>,
    /// Plan limits Claude handed its status line for this session (see `set_limits_dir`).
    limits: Mutex<Vec<crate::usage::Limit>>,
    /// The session Claude says the console has (its status line): followed over any other.
    prefer: Mutex<Option<String>>,
    stop: AtomicBool,
}

/// Where `agentdeck statusline` saves the plan limits of each session (`<session id>.json`).
static LIMITS_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_limits_dir(dir: PathBuf) {
    let _ = LIMITS_DIR.set(dir);
}

/// The plan limits saved for `session`, if any.
fn saved_limits(session: &str) -> Option<Vec<crate::usage::Limit>> {
    let p = LIMITS_DIR.get()?.join(format!("{session}.json"));
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    Some(crate::usage::claude_limits(&v))
}

/// Follows the session file of one Claude Code pane, in a thread of its own.
pub struct Watch(Arc<Shared>);

impl Watch {
    /// `resume`: the session id the pane resumes; otherwise the first new session file in
    /// the pane's project folder (after `since`) is taken, and later ones (/clear) followed.
    pub fn start(cwd: PathBuf, resume: Option<String>, since: SystemTime) -> Watch {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let _ = std::thread::Builder::new()
            .name("claude-color".into())
            .spawn(move || follow(&s, &cwd, resume.as_deref(), since));
        Watch(shared)
    }
    pub fn color(&self) -> Option<String> {
        self.0.color.lock().ok().and_then(|c| c.clone())
    }
    pub fn changes(&self) -> u64 {
        self.0.changes.load(Ordering::Relaxed)
    }
    pub fn ready(&self) -> bool {
        self.0.ready.load(Ordering::Relaxed)
    }
    /// Tokens, context and cost of the session so far (None before its first reply).
    pub fn usage(&self, today: &str) -> Option<crate::usage::Summary> {
        let mut t = self.0.usage.lock().ok()?;
        if t.is_empty() {
            return None;
        }
        let mut sum = t.summary_cached(today);
        if let Ok(l) = self.0.limits.lock() {
            sum.plan = l.clone();
        }
        Some(sum)
    }
    /// Follow session `id` (Claude's own word for what the console runs).
    pub fn prefer(&self, id: &str) {
        if let Ok(mut p) = self.0.prefer.lock() {
            if p.as_deref() != Some(id) {
                *p = Some(id.to_string());
            }
        }
    }
    /// The id of the session followed now (its file's name), to resume it later.
    pub fn session(&self) -> Option<String> {
        self.0
            .file
            .lock()
            .ok()?
            .as_deref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .map(String::from)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

fn created(p: &Path) -> Option<SystemTime> {
    let m = std::fs::metadata(p).ok()?;
    m.created().or_else(|_| m.modified()).ok()
}

/// Session files in the pane's project folders, created after `after`, not followed by
/// another pane: oldest first.
fn new_sessions(cwd: &Path, after: SystemTime) -> Vec<PathBuf> {
    let name = project_dir_name(cwd);
    let mut v: Vec<(SystemTime, PathBuf)> = Vec::new();
    for d in agentdeck_core::discover::claude_dirs() {
        let Ok(rd) = std::fs::read_dir(d.join("projects").join(&name)) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some(c) = created(&p).filter(|c| *c >= after) {
                v.push((c, p));
            }
        }
    }
    v.sort();
    let claimed = CLAIMED.lock().map(|c| c.clone()).unwrap_or_default();
    v.into_iter()
        .map(|(_, p)| p)
        .filter(|p| !claimed.contains(p))
        .collect()
}

pub fn resumed_file(id: &str) -> Option<PathBuf> {
    let file = format!("{id}.jsonl");
    agentdeck_core::discover::claude_dirs()
        .into_iter()
        .filter_map(|d| std::fs::read_dir(d.join("projects")).ok())
        .flat_map(|rd| rd.filter_map(|e| e.ok()))
        .map(|e| e.path().join(&file))
        .find(|p| p.is_file())
}

/// A session of this folder's project that was named `name` (`/rename`): a pane can resume a
/// session by its name, and then there is no file called after it.
fn named_file(cwd: &Path, name: &str) -> Option<PathBuf> {
    let project = project_dir_name(cwd);
    agentdeck_core::discover::claude_dirs()
        .into_iter()
        .find_map(|d| {
            agentdeck_core::discover::claude_session_by_name(
                &d.join("projects").join(&project),
                name,
            )
        })
}

fn follow(s: &Shared, cwd: &Path, resume: Option<&str>, since: SystemTime) {
    // a little slack: the file can appear just before the window notices the pane started
    let since = since.checked_sub(Duration::from_secs(5)).unwrap_or(since);
    let mut file: Option<PathBuf> = None;
    let mut offset = 0u64;
    let mut partial: Vec<u8> = Vec::new();
    let mut looked = std::time::Instant::now()
        .checked_sub(Duration::from_secs(60))
        .unwrap_or_else(std::time::Instant::now);
    // looking a session up by its name reads several files, so that is not done every time
    let mut named_looked = std::time::Instant::now()
        .checked_sub(Duration::from_secs(60))
        .unwrap_or_else(std::time::Instant::now);
    while !s.stop.load(Ordering::Relaxed) {
        // find the session's file; a newer one (after /clear) takes over
        if looked.elapsed() >= Duration::from_secs(2) {
            looked = std::time::Instant::now();
            let wanted = s.prefer.lock().ok().and_then(|p| p.clone());
            let stem = file
                .as_deref()
                .and_then(|f| f.file_stem())
                .and_then(|n| n.to_str())
                .map(String::from);
            let next = match (&file, resume) {
                _ if wanted.is_some() && wanted != stem => wanted.as_deref().and_then(resumed_file),
                // Claude says which session this console has, and it is the one followed: no
                // guessing from newer files in the folder (other Claudes there would take over,
                // and each switch back read the whole file again)
                _ if wanted.is_some() => None,
                (None, Some(id)) => resumed_file(id).or_else(|| {
                    if named_looked.elapsed() < Duration::from_secs(10) {
                        return None;
                    }
                    named_looked = std::time::Instant::now();
                    named_file(cwd, id)
                }),
                (None, None) => new_sessions(cwd, since).into_iter().next(),
                (Some(cur), _) => {
                    let after = created(cur).unwrap_or(since);
                    new_sessions(cwd, after + Duration::from_millis(1))
                        .into_iter()
                        .find(|p| p != cur)
                }
            };
            if let Some(n) = next.filter(|n| claim(n)) {
                if let Some(old) = file.take() {
                    release(&old);
                }
                // a new file is the same session going on: its colors count as changes
                let first = !s.ready.load(Ordering::Relaxed);
                if let Ok(mut f) = s.file.lock() {
                    *f = Some(n.clone());
                }
                // another file is another session (after /clear): its own totals
                if let Ok(mut u) = s.usage.lock() {
                    *u = Default::default();
                }
                file = Some(n);
                offset = 0;
                partial.clear();
                read_more(s, file.as_deref(), &mut offset, &mut partial, !first);
                s.ready.store(true, Ordering::Relaxed);
            }
        }
        read_more(s, file.as_deref(), &mut offset, &mut partial, true);
        // the plan limits, saved by the status line after each reply
        if let Some(l) = file
            .as_deref()
            .and_then(|f| f.file_stem())
            .and_then(|n| n.to_str())
            .and_then(saved_limits)
        {
            if let Ok(mut cur) = s.limits.lock() {
                *cur = l;
            }
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    if let Some(f) = file {
        release(&f);
    }
}

/// Read what was added to the file since `offset`; `live`: colors found are changes.
fn read_more(s: &Shared, file: Option<&Path>, offset: &mut u64, partial: &mut Vec<u8>, live: bool) {
    let Some(path) = file else {
        return;
    };
    let Ok(mut f) = File::open(path) else {
        return;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < *offset {
        *offset = 0; // rewritten
        partial.clear();
    }
    if len == *offset || f.seek(SeekFrom::Start(*offset)).is_err() {
        return;
    }
    let mut found: Option<String> = None;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        *offset += n as u64;
        partial.extend_from_slice(&buf[..n]);
        // whole lines only; the rest waits for the next read
        if let Some(end) = partial.iter().rposition(|b| *b == b'\n') {
            let mut usage = s.usage.lock().ok();
            for line in partial[..end].split(|b| *b == b'\n') {
                if let Some(c) = color_in_line(line) {
                    found = Some(c);
                }
                if let Some(u) = usage.as_mut() {
                    u.feed(line);
                }
            }
            drop(usage);
            partial.drain(..=end);
        }
        // a huge line (pasted image…) can't be a color line: don't keep it around
        if partial.len() > 4 << 20 {
            partial.clear();
        }
    }
    if let Some(c) = found {
        if let Ok(mut cur) = s.color.lock() {
            *cur = Some(c);
        }
        if live {
            s.changes.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_colors() {
        assert_eq!(nearest("#3B82F6"), Some("blue"));
        assert_eq!(nearest("#ff0000"), Some("red"));
        assert_eq!(nearest("#8B5CF6"), Some("purple"));
        assert_eq!(nearest("#22c55e"), Some("green"));
        assert_eq!(nearest("nope"), None);
        for (n, h) in COLORS {
            assert_eq!(nearest(h), Some(n));
        }
    }

    #[test]
    fn project_names() {
        assert_eq!(
            project_dir_name(Path::new(r"C:\Users\x\my app")),
            "C--Users-x-my-app"
        );
    }

    #[test]
    fn color_lines() {
        let l = br#"{"type":"agent-color","agentColor":"red","sessionId":"abc"}"#;
        assert_eq!(color_in_line(l).as_deref(), Some("red"));
        assert_eq!(
            color_in_line(br#"{"type":"user","message":"agent-color"}"#),
            None
        );
        assert_eq!(
            color_in_line(br#"{"type":"agent-color","agentColor":"chartreuse"}"#),
            None
        );
    }
}
