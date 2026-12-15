//! A plain log file for troubleshooting: `<home>/logs/agentdeck.log` (rotated at 1 MB, one old
//! copy kept as `agentdeck.log.1`). The window, the CLI and every pane supervisor append to it.

use std::io::Write;
use std::path::{Path, PathBuf};

const MAX: u64 = 1024 * 1024;

pub fn path(home: &Path) -> PathBuf {
    home.join("logs").join("agentdeck.log")
}

/// Append one line: `2026-12-15 18:40:01 [source] message`. Never fails loudly.
pub fn write(home: &Path, source: &str, msg: &str) {
    let p = path(home);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if std::fs::metadata(&p)
        .map(|m| m.len() > MAX)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&p, p.with_extension("log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
    {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        for line in msg.lines() {
            let _ = writeln!(f, "{ts} [{source}] {line}");
        }
    }
}

/// Last `n` lines of the log.
pub fn tail(home: &Path, n: usize) -> Vec<String> {
    let text = std::fs::read_to_string(path(home)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|s| s.to_string())
        .collect()
}
