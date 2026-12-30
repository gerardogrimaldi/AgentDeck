//! What is kept when a console stops with an error, so the reason can be looked for later:
//! `<home>/logs/stops/` has one file per stop (the newest 30), and `<home>/logs/claude/` Claude
//! Code's own debug logs when `claude_debug_log` is on (the newest 10). A restart deletes neither.

use std::path::{Path, PathBuf};

const STOPS: usize = 30;
const DEBUG_LOGS: usize = 10;

fn name_of(target: &str) -> String {
    target.replace(['/', '\\', ':'], "__")
}

fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    // the names begin with the time, so this is oldest first
    v.sort();
    v
}

/// Delete all but the newest `keep` files of `dir`.
fn prune(dir: &Path, keep: usize) {
    let v = files(dir);
    for old in &v[..v.len().saturating_sub(keep)] {
        let _ = std::fs::remove_file(old);
    }
}

/// Where a Claude pane starting now writes its debug log (the folder is made, old ones go).
pub fn claude_debug_file(home: &Path, target: &str) -> Option<PathBuf> {
    let dir = home.join("logs").join("claude");
    std::fs::create_dir_all(&dir).ok()?;
    prune(&dir, DEBUG_LOGS - 1);
    Some(dir.join(format!("{}__{}.txt", stamp(), name_of(target))))
}

fn latest_debug(home: &Path, target: &str) -> Option<PathBuf> {
    let end = format!("__{}.txt", name_of(target));
    files(&home.join("logs").join("claude"))
        .into_iter()
        .rev()
        .find(|p| p.to_string_lossy().ends_with(&end))
}

fn exit_text(code: i32) -> String {
    // a Windows crash code is unreadable as a signed number
    if !(0..=255).contains(&code) {
        format!("{code} (0x{:08X})", code as u32)
    } else {
        code.to_string()
    }
}

/// Whether the supervisor of `target` saw its program end: it says so on screen and in the log.
/// If it didn't, the supervisor was ended too.
fn ended_by_itself(target: &str, screen: &str, log: &[String]) -> bool {
    let me = format!("[{target}]");
    let mut said = false;
    for line in log.iter().filter(|l| l.contains(&me)) {
        if line.contains(" → ") {
            said = false; // a new run
        } else if line.contains("ended with exit code") {
            said = true;
        }
    }
    said || screen.contains("[agentdeck] exited with")
}

fn memory() -> String {
    let Ok(mut sys) = sysinfo::System::new() else {
        return "unknown".into();
    };
    sys.refresh_memory();
    let gb = |b: u64| b as f64 / (1024.0 * 1024.0 * 1024.0);
    format!(
        "{:.1} GB free of {:.1} GB",
        gb(sys.available_memory()),
        gb(sys.total_memory())
    )
}

/// Keep a report of a console that stopped with an error nobody asked for. `screen` is what it
/// showed last. Returns the file.
pub fn write(home: &Path, target: &str, code: i32, screen: &str) -> Option<PathBuf> {
    let dir = home.join("logs").join("stops");
    std::fs::create_dir_all(&dir).ok()?;
    let log = crate::log::tail(home, 400);
    let how = if ended_by_itself(target, screen, &log) {
        "The program ended by itself, and AgentDeck's supervisor saw it end."
    } else {
        "The console ended without its supervisor saying so: something ended them both, or the \
         supervisor crashed."
    };
    let recent = log[log.len().saturating_sub(25)..].join("\n");
    let debug = latest_debug(home, target)
        .map(|p| format!("Claude debug log: {}\n", p.display()))
        .unwrap_or_default();
    let body = format!(
        "AgentDeck {} stop report\n\n\
         Console:   {target}\n\
         When:      {}\n\
         Exit code: {}\n\
         Memory:    {}\n\
         {debug}\n\
         {how}\n\n\
         ---- The last lines of AgentDeck's log\n{recent}\n\n\
         ---- What the console showed last\n{}\n",
        crate::update::CURRENT,
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        exit_text(code),
        memory(),
        screen.trim_end(),
    );
    let file = dir.join(format!("{}__{}.txt", stamp(), name_of(target)));
    std::fs::write(&file, body).ok()?;
    prune(&dir, STOPS);
    crate::log::write(
        home,
        target,
        &format!("stop report kept: {}", file.display()),
    );
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_report_and_only_the_newest() {
        let home = std::env::temp_dir().join(format!("agentdeck-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let dir = home.join("logs").join("stops");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..STOPS + 5 {
            std::fs::write(dir.join(format!("2000-01-01_00-00-{i:02}__a.txt")), "x").unwrap();
        }
        crate::log::write(&home, "web/api", "web/api → server");
        let file = write(&home, "web/api", -1073741510, "boom\n").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("-1073741510 (0xC000013A)"), "{text}");
        assert!(text.contains("without its supervisor saying so"), "{text}");
        assert!(text.contains("boom"), "{text}");
        assert_eq!(files(&dir).len(), STOPS);
        crate::log::write(&home, "web/api", "ended with exit code 1");
        let second = write(&home, "web/api", 1, "").unwrap();
        let text = std::fs::read_to_string(&second).unwrap();
        assert!(text.contains("ended by itself"), "{text}");
        let _ = std::fs::remove_dir_all(&home);
    }
}
