//! Find agent sessions and local models already on this PC, so they can become panes in
//! one click. Read-only and defensive: these are internal formats of other tools; anything
//! that doesn't parse is skipped.
//!
//! - Claude Code: `<config dir>/projects/<folder>/<session id>.jsonl` for `~/.claude` and any
//!   `~/.claude-*` dir (and `CLAUDE_CONFIG_DIR`). Only the head (for `cwd`) and the tail (for the
//!   latest custom / AI title) of each file are read — they can be hundreds of MB.
//! - Codex: `~/.codex/sessions/**/rollout-*.jsonl` (first line: id, cwd) and
//!   `~/.codex/session_index.jsonl` (names).
//! - Ollama: `ollama list`.

use crate::model::*;
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const HEAD: u64 = 256 * 1024;
const TAIL: u64 = 2 * 1024 * 1024;
const MAX_AGE_DAYS: u64 = 90;
const MAX_PER_DIR: usize = 60;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Claude,
    Codex,
    Ollama,
}

#[derive(Debug, Clone, Serialize)]
pub struct Found {
    pub source: Source,
    /// Session id (Claude/Codex) or model name (Ollama).
    pub id: String,
    pub title: String,
    /// Folder the session ran in (resume only works from there).
    pub cwd: Option<String>,
    /// Claude config dir it belongs to (e.g. ~/.claude-personal); None = default ~/.claude.
    pub config_dir: Option<String>,
    /// Seconds since the Unix epoch.
    pub modified: u64,
    pub size_bytes: u64,
    /// Panes ("space/pane") that already resume this session / use this model.
    pub used_by: Vec<String>,
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_head(path: &Path, n: u64) -> String {
    let mut buf = Vec::new();
    if let Ok(f) = File::open(path) {
        let _ = f.take(n).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn read_tail(path: &Path, n: u64) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > n {
        let _ = f.seek(SeekFrom::Start(len - n));
    }
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let s = String::from_utf8_lossy(&buf).into_owned();
    // drop the first (probably cut) line
    if len > n {
        s.split_once('\n')
            .map(|(_, r)| r.to_string())
            .unwrap_or_default()
    } else {
        s
    }
}

fn str_field(line: &str, key: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    v.get(key)?.as_str().map(String::from)
}

fn shorten(s: &str, n: usize) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > n {
        format!("{}…", one.chars().take(n).collect::<String>())
    } else {
        one
    }
}

/// The custom name (`/rename`) a session file ends with, if any.
fn custom_title(path: &Path) -> Option<String> {
    read_tail(path, TAIL)
        .lines()
        .filter(|l| l.contains("\"custom-title\""))
        .filter_map(|l| str_field(l, "customTitle"))
        .next_back()
}

/// The session in `project` (a folder of session files) that was named `name` (`/rename`):
/// the one used most recently if several have it.
pub fn claude_session_by_name(project: &Path, name: &str) -> Option<PathBuf> {
    let mut files: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(project)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files
        .into_iter()
        .find(|(_, p)| custom_title(p).as_deref() == Some(name))
        .map(|(_, p)| p)
}

/// The file of a Claude session (by its id), if it still exists.
pub fn claude_session_file(id: &str) -> Option<PathBuf> {
    let file = format!("{id}.jsonl");
    claude_dirs()
        .into_iter()
        .filter_map(|d| std::fs::read_dir(d.join("projects")).ok())
        .flat_map(|rd| rd.filter_map(|e| e.ok()))
        .map(|p| p.path().join(&file))
        .find(|p| p.is_file())
}

/// What to give `claude --resume` for a session: its name when it has one that no other
/// session in the same project folder has (so it can't be mixed up), else its id.
pub fn claude_resume_arg(id: &str) -> String {
    let file = format!("{id}.jsonl");
    for dir in claude_dirs() {
        let Ok(projects) = std::fs::read_dir(dir.join("projects")) else {
            continue;
        };
        for project in projects.filter_map(|e| e.ok()) {
            let path = project.path().join(&file);
            if !path.is_file() {
                continue;
            }
            let Some(name) = custom_title(&path) else {
                return id.to_string();
            };
            let taken = std::fs::read_dir(project.path())
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p != &path && p.extension().and_then(|x| x.to_str()) == Some("jsonl"))
                .any(|p| custom_title(&p).as_deref() == Some(name.as_str()));
            return if taken { id.to_string() } else { name };
        }
    }
    id.to_string()
}

/// Claude config folders named by a profile (`CLAUDE_CONFIG_DIR`) that are not under the usual
/// names: remembered as panes are launched, so their sessions are found too.
static EXTRA_CLAUDE_DIRS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub fn register_claude_dir(dir: &Path) {
    if let Ok(mut v) = EXTRA_CLAUDE_DIRS.lock() {
        if !v.iter().any(|d| d == dir) {
            v.push(dir.to_path_buf());
        }
    }
}

/// Claude Code config dirs: ~/.claude, ~/.claude-*, $CLAUDE_CONFIG_DIR, and the ones profiles name.
pub fn claude_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = dirs::home_dir() {
        if let Ok(rd) = std::fs::read_dir(&home) {
            for e in rd.filter_map(|e| e.ok()) {
                let n = e.file_name().to_string_lossy().to_string();
                if (n == ".claude" || n.starts_with(".claude-"))
                    && e.path().join("projects").is_dir()
                {
                    v.push(e.path());
                }
            }
        }
    }
    let from_env = std::env::var("CLAUDE_CONFIG_DIR").ok().map(PathBuf::from);
    let extra = EXTRA_CLAUDE_DIRS
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();
    for p in from_env.into_iter().chain(extra) {
        if p.join("projects").is_dir() && !v.contains(&p) {
            v.push(p);
        }
    }
    v.sort();
    v
}

fn claude_sessions(dir: &Path, cutoff: SystemTime) -> Vec<Found> {
    let mut files: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let Ok(projects) = std::fs::read_dir(dir.join("projects")) else {
        return vec![];
    };
    for p in projects.filter_map(|e| e.ok()) {
        let Ok(rd) = std::fs::read_dir(p.path()) else {
            continue;
        };
        for f in rd.filter_map(|e| e.ok()) {
            let path = f.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(meta) = f.metadata() else { continue };
            let m = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if m >= cutoff {
                files.push((path, m, meta.len()));
            }
        }
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.1));
    files.truncate(MAX_PER_DIR);
    let is_default = dir.file_name().and_then(|n| n.to_str()) == Some(".claude");
    files
        .into_iter()
        .filter_map(|(path, m, size)| {
            let id = path.file_stem()?.to_str()?.to_string();
            let head = read_head(&path, HEAD);
            let cwd = head
                .lines()
                .filter(|l| l.contains("\"cwd\""))
                .find_map(|l| str_field(l, "cwd"));
            let tail = read_tail(&path, TAIL);
            let mut custom = None;
            let mut ai = None;
            for l in tail.lines() {
                if l.contains("\"custom-title\"") {
                    if let Some(t) = str_field(l, "customTitle") {
                        custom = Some(t);
                    }
                } else if l.contains("\"ai-title\"") {
                    if let Some(t) = str_field(l, "aiTitle") {
                        ai = Some(t);
                    }
                } else if l.contains("\"type\":\"summary\"") {
                    if let Some(t) = str_field(l, "summary") {
                        ai.get_or_insert(t);
                    }
                }
            }
            if custom.is_none() && ai.is_none() && head.is_empty() {
                return None;
            }
            let title = custom.or(ai).map(|t| shorten(&t, 90)).unwrap_or_else(|| {
                cwd.as_deref()
                    .map(folder_name)
                    .unwrap_or_else(|| id.clone())
            });
            Some(Found {
                source: Source::Claude,
                id,
                title,
                cwd,
                config_dir: (!is_default).then(|| dir.display().to_string()),
                modified: secs(m),
                size_bytes: size,
                used_by: vec![],
            })
        })
        .collect()
}

fn folder_name(p: &str) -> String {
    p.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(p)
        .to_string()
}

fn codex_sessions(cutoff: SystemTime) -> Vec<Found> {
    let Some(home) = dirs::home_dir() else {
        return vec![];
    };
    let root = home.join(".codex");
    let mut names: HashMap<String, String> = HashMap::new();
    if let Ok(f) = File::open(root.join("session_index.jsonl")) {
        for l in BufReader::new(f).lines().map_while(Result::ok) {
            if let (Some(id), Some(n)) = (str_field(&l, "id"), str_field(&l, "thread_name")) {
                names.insert(id, n);
            }
        }
    }
    let mut files = Vec::new();
    let mut stack = vec![root.join("sessions")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                if let Ok(meta) = e.metadata() {
                    let m = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    if m >= cutoff {
                        files.push((p, m, meta.len()));
                    }
                }
            }
        }
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.1));
    files.truncate(MAX_PER_DIR);
    files
        .into_iter()
        .filter_map(|(path, m, size)| {
            let head = read_head(&path, HEAD);
            let first = head.lines().next()?;
            let v: serde_json::Value = serde_json::from_str(first).ok()?;
            let payload = v.get("payload")?;
            let id = payload.get("id")?.as_str()?.to_string();
            let cwd = payload
                .get("cwd")
                .and_then(|c| c.as_str())
                .map(String::from);
            let title = names.get(&id).map(|t| shorten(t, 90)).unwrap_or_else(|| {
                cwd.as_deref()
                    .map(folder_name)
                    .unwrap_or_else(|| id.clone())
            });
            Some(Found {
                source: Source::Codex,
                id,
                title,
                cwd,
                config_dir: None,
                modified: secs(m),
                size_bytes: size,
                used_by: vec![],
            })
        })
        .collect()
}

/// Models from the local Ollama server's API (2 s timeout; never blocks discovery).
fn ollama_models() -> Vec<Found> {
    use std::io::Write;
    use std::net::TcpStream;
    let host = std::env::var("OLLAMA_HOST")
        .ok()
        .filter(|h| !h.is_empty() && !h.starts_with("0.0.0.0"));
    let addr = host
        .map(|h| h.trim_start_matches("http://").to_string())
        .unwrap_or_else(|| "127.0.0.1:11434".into());
    let Ok(sock) = addr
        .parse::<std::net::SocketAddr>()
        .or_else(|_| "127.0.0.1:11434".parse())
    else {
        return vec![];
    };
    let Ok(mut s) = TcpStream::connect_timeout(&sock, Duration::from_millis(500)) else {
        return vec![];
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    if s.write_all(b"GET /api/tags HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return vec![];
    }
    let mut resp = Vec::new();
    let _ = s.take(4 * 1024 * 1024).read_to_end(&mut resp);
    let text = String::from_utf8_lossy(&resp);
    let Some((_, body)) = text.split_once("\r\n\r\n") else {
        return vec![];
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return vec![];
    };
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str().map(String::from))
        .map(|name| Found {
            source: Source::Ollama,
            title: format!("Claude Code on {name}"),
            id: name,
            cwd: None,
            config_dir: None,
            modified: 0,
            size_bytes: 0,
            used_by: vec![],
        })
        .collect()
}

/// Everything found, newest first, marked with the panes that already use it.
pub fn discover(cfg: &Config) -> Vec<Found> {
    let cutoff = SystemTime::now() - Duration::from_secs(MAX_AGE_DAYS * 86_400);
    let mut all: Vec<Found> = Vec::new();
    for d in claude_dirs() {
        all.extend(claude_sessions(&d, cutoff));
    }
    all.extend(codex_sessions(cutoff));
    all.sort_by_key(|a| std::cmp::Reverse(a.modified));
    all.extend(ollama_models());
    for f in &mut all {
        for s in &cfg.spaces {
            for p in &s.panes {
                let Some(a) = &p.agent else { continue };
                // resume can be the session id or its name
                let resumes = |r: &Option<String>| {
                    r.as_deref()
                        .is_some_and(|r| r == f.id || r.eq_ignore_ascii_case(&f.title))
                };
                let hit = match f.source {
                    Source::Claude => {
                        matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude)
                            && resumes(&a.resume)
                    }
                    Source::Codex => a.kind == AgentKind::Codex && resumes(&a.resume),
                    Source::Ollama => {
                        a.kind == AgentKind::OllamaClaude && a.model.as_deref() == Some(&f.id)
                    }
                };
                if hit {
                    f.used_by.push(format!("{}/{}", s.id, p.id));
                }
            }
        }
    }
    all
}

/// A pane for a found session/model, plus the profile it needs (for non-default Claude dirs).
pub fn to_pane(cfg: &Config, f: &Found, id: &str) -> (Pane, Option<(String, String)>) {
    let mut pane = Pane {
        id: id.to_string(),
        name: Some(f.title.clone()),
        kind: PaneKind::Agent,
        cwd: f.cwd.clone(),
        ..Default::default()
    };
    let mut profile = None;
    pane.agent = Some(match f.source {
        Source::Claude => Agent {
            kind: AgentKind::Claude,
            resume: Some(f.id.clone()),
            ..Default::default()
        },
        Source::Codex => Agent {
            kind: AgentKind::Codex,
            resume: Some(f.id.clone()),
            ..Default::default()
        },
        Source::Ollama => Agent {
            kind: AgentKind::OllamaClaude,
            model: Some(f.id.clone()),
            ..Default::default()
        },
    });
    if let Some(dir) = &f.config_dir {
        // reuse a profile that already points to this dir, else propose one named after it
        let existing = cfg
            .profiles
            .iter()
            .find(|(_, vars)| {
                vars.get("CLAUDE_CONFIG_DIR")
                    .is_some_and(|v| same_path(&crate::util::expand(v), dir))
            })
            .map(|(n, _)| n.clone());
        let name = existing
            .clone()
            .unwrap_or_else(|| crate::util::slugify(folder_name(dir).trim_start_matches('.')));
        if existing.is_none() {
            profile = Some((name.clone(), dir.clone()));
        }
        pane.profile = Some(name);
    }
    (pane, profile)
}

fn same_path(a: &str, b: &str) -> bool {
    let n = |s: &str| {
        s.trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase()
    };
    n(a) == n(b)
}

/// Add a found session/model as a pane of `space` (creating the profile if needed).
/// Returns the new pane id.
pub fn add_to_space(cfg: &mut Config, f: &Found, space: &str) -> anyhow::Result<String> {
    let base = match f.source {
        Source::Claude => "claude",
        Source::Codex => "codex",
        Source::Ollama => "local-claude",
    };
    let s = cfg
        .space(space)
        .ok_or_else(|| anyhow::anyhow!("no space '{space}'"))?;
    let mut id = base.to_string();
    let mut n = 2;
    while s.pane(&id).is_some() {
        id = format!("{base}-{n}");
        n += 1;
    }
    let (pane, profile) = to_pane(cfg, f, &id);
    if let Some((name, dir)) = profile {
        cfg.profiles
            .entry(name)
            .or_default()
            .insert("CLAUDE_CONFIG_DIR".into(), dir);
    }
    cfg.space_mut(space).expect("checked").panes.push(pane);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_found_by_its_name() {
        let d = std::env::temp_dir().join(format!("agentdeck-named-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let title =
            |name: &str| format!("{{\"type\":\"custom-title\",\"customTitle\":\"{name}\"}}\n");
        std::fs::write(d.join("old-id.jsonl"), title("Proyects-N")).unwrap();
        std::fs::write(d.join("other-id.jsonl"), title("something else")).unwrap();
        // the same name on a newer session: that one wins
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(d.join("new-id.jsonl"), title("Proyects-N")).unwrap();
        let found = claude_session_by_name(&d, "Proyects-N").unwrap();
        assert_eq!(found.file_stem().unwrap(), "new-id");
        assert_eq!(
            claude_session_by_name(&d, "something else")
                .unwrap()
                .file_stem()
                .unwrap(),
            "other-id"
        );
        assert!(claude_session_by_name(&d, "nope").is_none());
        assert!(claude_session_by_name(&d.join("missing"), "Proyects-N").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn claude_file_parsing() {
        let d = std::env::temp_dir().join(format!("agentdeck-disc-{}", std::process::id()));
        let proj = d.join(".claude-test").join("projects").join("C--x");
        std::fs::create_dir_all(&proj).unwrap();
        let f = proj.join("abc-123.jsonl");
        std::fs::write(
            &f,
            "{\"type\":\"user\",\"cwd\":\"C:\\\\x\\\\proj\"}\n{\"type\":\"ai-title\",\"aiTitle\":\"Fix   the build\",\"sessionId\":\"abc-123\"}\n{\"type\":\"custom-title\",\"customTitle\":\"My Game\",\"sessionId\":\"abc-123\"}\n",
        )
        .unwrap();
        let found = claude_sessions(&d.join(".claude-test"), SystemTime::UNIX_EPOCH);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "abc-123");
        assert_eq!(found[0].title, "My Game");
        assert_eq!(found[0].cwd.as_deref(), Some("C:\\x\\proj"));
        assert!(found[0].config_dir.is_some());

        let mut cfg: Config = toml::from_str("[[spaces]]\nid = \"s\"").unwrap();
        let id = add_to_space(&mut cfg, &found[0], "s").unwrap();
        assert_eq!(id, "claude");
        let p = cfg.space("s").unwrap().pane("claude").unwrap();
        assert_eq!(p.agent.as_ref().unwrap().resume.as_deref(), Some("abc-123"));
        assert_eq!(p.profile.as_deref(), Some("claude-test"));
        assert!(cfg.profiles["claude-test"]["CLAUDE_CONFIG_DIR"].ends_with(".claude-test"));
        assert!(crate::validate::validate(&cfg).is_empty());
        // a second one gets a new id and reuses the profile
        let id2 = add_to_space(&mut cfg, &found[0], "s").unwrap();
        assert_eq!(id2, "claude-2");
        assert_eq!(cfg.profiles.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tail_drops_cut_line() {
        let d = std::env::temp_dir().join(format!("agentdeck-tail-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("t.txt");
        std::fs::write(&f, "aaaa\nbbbb\ncccc\n").unwrap();
        assert_eq!(read_tail(&f, 7), "cccc\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
