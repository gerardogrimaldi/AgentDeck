//! Tokens, context and plan use of a Codex pane, from its session file
//! (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`). Codex writes a `token_count` event after
//! each reply with the running totals, the last reply's size, the context window and how much
//! of the plan's limits is used. No list prices here: Codex shows tokens and plan use.

use crate::usage::{Limit, Summary};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

/// What a Codex session file says so far.
#[derive(Clone, Debug, Default)]
pub struct CodexTally {
    model: String,
    tokens: u64,
    input: u64,
    cached: u64,
    context: u64,
    window: u64,
    plan: Vec<Limit>,
    /// Tokens of replies stamped `day`.
    day: String,
    day_tokens: u64,
    seen: bool,
    /// Reading started partway into a long file: the first count only sets the starting
    /// point, so today's tokens don't take the whole session's total at once.
    from_tail: bool,
}

impl CodexTally {
    /// Take one line (anything but a model change or a token count is skipped).
    pub fn feed(&mut self, line: &[u8], today: &str) {
        let token = contains(line, b"\"token_count\"");
        if !token && !contains(line, b"\"turn_context\"") {
            return;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
            return;
        };
        let p = &v["payload"];
        if v["type"] == "turn_context" {
            if let Some(m) = p["model"].as_str() {
                self.model = m.to_string();
            }
            return;
        }
        if p["type"] != "token_count" {
            return;
        }
        let info = &p["info"];
        if info.is_object() {
            let total = &info["total_token_usage"];
            let n = |o: &serde_json::Value, k: &str| o[k].as_u64().unwrap_or(0);
            let before = self.tokens;
            self.input = n(total, "input_tokens");
            self.cached = n(total, "cached_input_tokens");
            // what Codex itself counts: input not served from the cache, plus output. Its
            // total_tokens counts the whole cached context again with every request (hundreds of
            // millions over a long session)
            self.tokens = self.input.saturating_sub(self.cached) + n(total, "output_tokens");
            let last = &info["last_token_usage"];
            self.context = n(last, "total_tokens");
            self.window = n(info, "model_context_window");
            if self.day != today {
                self.day = today.to_string();
                self.day_tokens = 0;
            }
            if std::mem::take(&mut self.from_tail) {
                // where reading started: count from here on
            } else if v["timestamp"]
                .as_str()
                .is_some_and(|t| t.starts_with(today))
            {
                self.day_tokens += self.tokens.saturating_sub(before);
            }
            self.seen = true;
        }
        let limits = &p["rate_limits"];
        if limits.is_object() {
            self.plan = ["primary", "secondary"]
                .iter()
                .filter_map(|k| {
                    let l = &limits[*k];
                    let used = l["used_percent"].as_f64()? as f32;
                    let mins = l["window_minutes"].as_u64().unwrap_or(0);
                    Some(Limit {
                        span: span(mins),
                        used,
                        resets: l["resets_at"].as_u64(),
                    })
                })
                .collect();
        }
    }

    pub fn summary(&self) -> Option<Summary> {
        self.seen.then(|| Summary {
            model: self.model.clone(),
            tokens: self.tokens,
            cached: if self.input > 0 {
                self.cached as f32 / self.input as f32
            } else {
                0.0
            },
            context: self.context,
            window: self.window,
            cost: None,
            today: 0.0,
            today_tokens: self.day_tokens,
            local: false,
            plan: self.plan.clone(),
        })
    }
}

/// 300 → "5h", 10080 → "week", 1440 → "day".
fn span(mins: u64) -> String {
    match mins {
        10_080 => "week".into(),
        1_440 => "day".into(),
        m if m >= 60 && m % 60 == 0 => format!("{}h", m / 60),
        m => format!("{m}m"),
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Session files followed by some pane (two panes in one folder take different ones).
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
    tally: Mutex<CodexTally>,
    stop: AtomicBool,
}

/// Follows the session file of one Codex pane, in a thread of its own.
pub struct Watch(Arc<Shared>);

impl Watch {
    /// `resume`: the session id the pane resumes; otherwise the first new session started in
    /// `cwd` after `since` is taken, and later ones in that folder (/new) followed. `home`: the
    /// pane's own Codex folder (`CODEX_HOME` of its account), else the usual one.
    pub fn start(
        cwd: PathBuf,
        resume: Option<String>,
        since: SystemTime,
        home: Option<PathBuf>,
    ) -> Watch {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let root = sessions_root(home);
        let _ = std::thread::Builder::new()
            .name("codex-usage".into())
            .spawn(move || follow(&s, root, &cwd, resume.as_deref(), since));
        Watch(shared)
    }

    /// Tokens, context and plan use so far (None before the first reply).
    pub fn usage(&self) -> Option<Summary> {
        self.0.tally.lock().ok()?.summary()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

fn sessions_root(home: Option<PathBuf>) -> Option<PathBuf> {
    let home = home
        .or_else(|| std::env::var_os("CODEX_HOME").map(PathBuf::from))
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| PathBuf::from(h).join(".codex"))
        })?;
    Some(home.join("sessions"))
}

/// The newest day folders (sessions/YYYY/MM/DD), newest first.
fn day_dirs(root: &Path, keep: usize) -> Vec<PathBuf> {
    let sorted = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.reverse();
        v
    };
    let mut out = Vec::new();
    for y in sorted(root) {
        for m in sorted(&y) {
            for d in sorted(&m) {
                out.push(d);
                if out.len() >= keep {
                    return out;
                }
            }
        }
    }
    out
}

/// The folder a session file was started in (its first line).
fn file_cwd(p: &Path) -> Option<String> {
    let f = File::open(p).ok()?;
    let mut first = String::new();
    BufReader::new(f.take(1 << 20)).read_line(&mut first).ok()?;
    let v: serde_json::Value = serde_json::from_str(&first).ok()?;
    v["payload"]["cwd"].as_str().map(String::from)
}

fn same_dir(a: &str, b: &Path) -> bool {
    let n = |s: &str| {
        s.trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase()
    };
    n(a) == n(&b.to_string_lossy())
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok()?.modified().ok()
}

/// Session files of `cwd` written since `after`, not followed by another pane: the most
/// recently written first. A resumed session keeps writing to its old file, in the folder of
/// the day it began, so every day folder is looked at, not only the newest.
fn active_sessions(root: &Option<PathBuf>, cwd: &Path, after: SystemTime) -> Vec<PathBuf> {
    let Some(root) = root else {
        return vec![];
    };
    let mut v: Vec<(SystemTime, PathBuf)> = Vec::new();
    for d in day_dirs(root, usize::MAX) {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            if let Some(m) = modified(&p).filter(|m| *m >= after) {
                v.push((m, p));
            }
        }
    }
    v.sort();
    v.reverse();
    let claimed = CLAIMED.lock().map(|c| c.clone()).unwrap_or_default();
    v.into_iter()
        .map(|(_, p)| p)
        .filter(|p| !claimed.contains(p))
        .filter(|p| file_cwd(p).is_some_and(|c| same_dir(&c, cwd)))
        .collect()
}

/// Whether to move from the followed file to `cand`: `cand` was written later, and the
/// followed one has been quiet a while (so two live sessions in one folder don't swap back
/// and forth).
fn should_switch(cur: Option<SystemTime>, cand: Option<SystemTime>, now: SystemTime) -> bool {
    match (cur, cand) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(c), Some(n)) => {
            n > c && now.duration_since(c).unwrap_or_default() >= Duration::from_secs(10)
        }
    }
}

/// Past this size, a file taken up is read from its last part only.
const TAIL: u64 = 8 << 20;

/// A resumed session's file: its name ends with the session id.
fn resumed_file(root: &Option<PathBuf>, id: &str) -> Option<PathBuf> {
    let root = root.clone()?;
    let end = format!("{id}.jsonl");
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).ok()?.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(&end))
            {
                return Some(p);
            }
        }
    }
    None
}

fn follow(s: &Shared, root: Option<PathBuf>, cwd: &Path, resume: Option<&str>, since: SystemTime) {
    let since = since.checked_sub(Duration::from_secs(5)).unwrap_or(since);
    let mut file: Option<PathBuf> = None;
    let mut offset = 0u64;
    let mut partial: Vec<u8> = Vec::new();
    // reading began mid-line (from a file's last part): drop up to the first line end
    let mut skip_line = false;
    let mut looked = std::time::Instant::now()
        .checked_sub(Duration::from_secs(60))
        .unwrap_or_else(std::time::Instant::now);
    while !s.stop.load(Ordering::Relaxed) {
        if looked.elapsed() >= Duration::from_secs(3) {
            looked = std::time::Instant::now();
            let next = match (&file, resume) {
                (None, Some(id)) => resumed_file(&root, id)
                    .or_else(|| active_sessions(&root, cwd, since).into_iter().next()),
                (None, None) => active_sessions(&root, cwd, since).into_iter().next(),
                (Some(cur), _) => active_sessions(&root, cwd, since)
                    .into_iter()
                    .find(|p| p != cur)
                    .filter(|p| should_switch(modified(cur), modified(p), SystemTime::now())),
            };
            if let Some(n) = next.filter(|n| claim(n)) {
                if let Some(old) = file.take() {
                    release(&old);
                }
                let len = std::fs::metadata(&n).map(|m| m.len()).unwrap_or(0);
                let tail = len > 2 * TAIL;
                if let Ok(mut t) = s.tally.lock() {
                    *t = CodexTally {
                        from_tail: tail,
                        ..Default::default()
                    };
                }
                file = Some(n);
                offset = if tail { len - TAIL } else { 0 };
                partial.clear();
                skip_line = tail;
            }
        }
        read_more(
            s,
            file.as_deref(),
            &mut offset,
            &mut partial,
            &mut skip_line,
        );
        std::thread::sleep(Duration::from_millis(900));
    }
    if let Some(f) = file {
        release(&f);
    }
}

fn read_more(
    s: &Shared,
    file: Option<&Path>,
    offset: &mut u64,
    partial: &mut Vec<u8>,
    skip_line: &mut bool,
) {
    let Some(path) = file else {
        return;
    };
    let Ok(mut f) = File::open(path) else {
        return;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len < *offset {
        *offset = 0;
        partial.clear();
    }
    if len == *offset || f.seek(SeekFrom::Start(*offset)).is_err() {
        return;
    }
    let today = crate::usage::today_utc();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        *offset += n as u64;
        partial.extend_from_slice(&buf[..n]);
        if *skip_line {
            match partial.iter().position(|b| *b == b'\n') {
                Some(i) => {
                    partial.drain(..=i);
                    *skip_line = false;
                }
                None => {
                    partial.clear();
                    continue;
                }
            }
        }
        if let Some(end) = partial.iter().rposition(|b| *b == b'\n') {
            if let Ok(mut t) = s.tally.lock() {
                for line in partial[..end].split(|b| *b == b'\n') {
                    t.feed(line, &today);
                }
            }
            partial.drain(..=end);
        }
        if partial.len() > 8 << 20 {
            partial.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTX: &str =
        r#"{"timestamp":"2026-12-19T01:00:00Z","type":"turn_context","payload":{"model":"gpt-x"}}"#;
    const EMPTY: &str = r#"{"timestamp":"2026-12-19T01:00:01Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":30.0,"window_minutes":300},"secondary":{"used_percent":70.0,"window_minutes":10080}}}}"#;
    const COUNT: &str = r#"{"timestamp":"2026-12-19T01:00:02Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"output_tokens":50,"total_tokens":1050},"last_token_usage":{"input_tokens":400,"output_tokens":20,"total_tokens":420},"model_context_window":475000},"rate_limits":{"primary":{"used_percent":35.0,"window_minutes":300},"secondary":{"used_percent":79.0,"window_minutes":10080,"resets_at":1798409906}}}}"#;

    #[test]
    fn reads_codex_counts() {
        let mut t = CodexTally::default();
        t.feed(CTX.as_bytes(), "2026-12-19");
        t.feed(EMPTY.as_bytes(), "2026-12-19");
        assert!(t.summary().is_none(), "no reply yet");
        t.feed(COUNT.as_bytes(), "2026-12-19");
        let s = t.summary().unwrap();
        assert_eq!(s.model, "gpt-x");
        // 1000 in, 800 of them from the cache, 50 out: 250, as Codex counts
        assert_eq!(s.tokens, 250);
        assert_eq!(s.context, 420);
        assert_eq!(s.window, 475_000);
        assert!((s.cached - 0.8).abs() < 1e-6);
        assert_eq!(s.today_tokens, 250);
        assert_eq!(s.cost, None);
        assert!(!s.local);
        assert_eq!(
            s.plan,
            vec![
                Limit {
                    span: "5h".into(),
                    used: 35.0,
                    resets: None
                },
                Limit {
                    span: "week".into(),
                    used: 79.0,
                    resets: Some(1_798_409_906)
                }
            ]
        );
    }

    #[test]
    fn tail_start_does_not_count_today() {
        let mut t = CodexTally {
            from_tail: true,
            ..Default::default()
        };
        t.feed(COUNT.as_bytes(), "2026-12-19");
        let s = t.summary().unwrap();
        // 1000 in, 800 of them from the cache, 50 out: 250, as Codex counts
        assert_eq!(s.tokens, 250);
        assert_eq!(s.today_tokens, 0);
    }

    #[test]
    fn switches_only_when_the_old_file_is_quiet() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let s = Duration::from_secs;
        assert!(should_switch(None, Some(t0), t0));
        assert!(!should_switch(Some(t0), None, t0));
        // newer, old one quiet for 30s
        assert!(should_switch(Some(t0), Some(t0 + s(25)), t0 + s(30)));
        // newer, but the old one wrote 3s ago
        assert!(!should_switch(Some(t0), Some(t0 + s(1)), t0 + s(3)));
        // older than the followed one
        assert!(!should_switch(Some(t0 + s(5)), Some(t0), t0 + s(60)));
    }

    #[test]
    fn spans_and_dirs() {
        assert_eq!(span(300), "5h");
        assert_eq!(span(10_080), "week");
        assert_eq!(span(45), "45m");
        assert!(same_dir(r"C:\x\Proj\", Path::new(r"c:\x\proj")));
        assert!(!same_dir(r"C:\x\other", Path::new(r"c:\x\proj")));
    }
}
