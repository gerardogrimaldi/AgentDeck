//! App-level startup: which spaces to start when AgentDeck opens, and "launch with Windows".
//! See docs/STARTUP.md.

use crate::model::*;
use crate::util::expand;
use crate::validate::parse_hours;
use chrono::{Datelike, Local, NaiveDateTime, Timelike, Weekday};

/// Spaces to start on app start, in order, each with the reason it was skipped if not.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub space: String,
    pub start: bool,
    pub reason: String,
}

pub fn plan(cfg: &Config) -> Vec<Decision> {
    plan_at(cfg, Local::now().naive_local(), &|p| {
        std::path::Path::new(&expand(p)).exists()
    })
}

pub fn plan_at(cfg: &Config, now: NaiveDateTime, exists: &dyn Fn(&str) -> bool) -> Vec<Decision> {
    if cfg.settings.startup.on_app_start == OnAppStart::Nothing {
        return Vec::new();
    }
    let mut spaces: Vec<&Space> = cfg.spaces.iter().filter(|s| s.startup.autostart).collect();
    spaces.sort_by_key(|s| s.startup.order);
    spaces
        .into_iter()
        .map(|s| {
            let (start, reason) = check(s, now, exists);
            Decision {
                space: s.id.clone(),
                start,
                reason,
            }
        })
        .collect()
}

fn check(s: &Space, now: NaiveDateTime, exists: &dyn Fn(&str) -> bool) -> (bool, String) {
    if let Some(p) = &s.startup.when_path_exists {
        if !exists(p) {
            return (false, format!("{p} does not exist"));
        }
    }
    if let Some(w) = &s.startup.when {
        if !w.days.is_empty() {
            let today = match now.weekday() {
                Weekday::Mon => "mon",
                Weekday::Tue => "tue",
                Weekday::Wed => "wed",
                Weekday::Thu => "thu",
                Weekday::Fri => "fri",
                Weekday::Sat => "sat",
                Weekday::Sun => "sun",
            };
            if !w.days.iter().any(|d| d == today) {
                return (false, format!("not on {today}"));
            }
        }
        if let Some(h) = &w.hours {
            if let Some(((ah, am), (bh, bm))) = parse_hours(h) {
                let m = now.hour() * 60 + now.minute();
                let (a, b) = (ah * 60 + am, bh * 60 + bm);
                let inside = if a <= b {
                    m >= a && m < b
                } else {
                    m >= a || m < b
                };
                if !inside {
                    return (false, format!("outside {h}"));
                }
            }
        }
    }
    (true, "autostart".into())
}

/// Register or unregister AgentDeck in HKCU\…\Run (per user, no admin).
/// Only called when the setting is changed or on app start to keep it in sync.
#[cfg(windows)]
pub fn sync_launch_with_windows(enabled: bool, exe: &std::path::Path) -> anyhow::Result<()> {
    // the Store version starts with Windows through its package startup task instead
    if crate::packaged::is_packaged() {
        return Ok(());
    }
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let present = std::process::Command::new("reg")
        .args(["query", KEY, "/v", "AgentDeck"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let status = if enabled {
        std::process::Command::new("reg")
            .args([
                "add",
                KEY,
                "/v",
                "AgentDeck",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\" --startup", exe.display()),
                "/f",
            ])
            .output()?
            .status
    } else if present {
        std::process::Command::new("reg")
            .args(["delete", KEY, "/v", "AgentDeck", "/f"])
            .output()?
            .status
    } else {
        return Ok(());
    };
    anyhow::ensure!(status.success(), "could not update {KEY}");
    Ok(())
}

/// Linux: an XDG autostart entry (~/.config/autostart/agentdeck.desktop), what desktops read at
/// login. macOS: a LaunchAgent (~/Library/LaunchAgents/com.agentdeck.app.plist).
#[cfg(not(windows))]
pub fn sync_launch_with_windows(enabled: bool, exe: &std::path::Path) -> anyhow::Result<()> {
    use anyhow::Context;
    let home = dirs::home_dir().context("no home folder")?;
    let (file, text) = if cfg!(target_os = "macos") {
        let f = home.join("Library/LaunchAgents/com.agentdeck.app.plist");
        let esc = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let t = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.agentdeck.app</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>--startup</string></array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#,
            esc(&exe.display().to_string())
        );
        (f, t)
    } else {
        let dir = dirs::config_dir()
            .unwrap_or_else(|| home.join(".config"))
            .join("autostart");
        // Exec quoting (desktop entry spec): the path in double quotes, \ " ` $ escaped
        let q = exe
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
            .replace('$', "\\$");
        let t = format!(
            "[Desktop Entry]\nType=Application\nName=AgentDeck\nExec=\"{q}\" --startup\nX-GNOME-Autostart-enabled=true\nTerminal=false\n"
        );
        (dir.join("agentdeck.desktop"), t)
    };
    if enabled {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&file, text).with_context(|| format!("writing {}", file.display()))?;
        }
    } else if file.exists() {
        std::fs::remove_file(&file).with_context(|| format!("removing {}", file.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn cfg() -> Config {
        toml::from_str(
            r#"
            [[spaces]]
            id = "late"
            startup = { autostart = true, order = 5 }
            [[spaces]]
            id = "first"
            startup = { autostart = true, order = 1, when = { days = ["mon","tue","wed","thu","fri"], hours = "08:00-20:00" } }
            [[spaces]]
            id = "drive"
            startup = { autostart = true, order = 2, when_path_exists = "X:\\gone" }
            [[spaces]]
            id = "manual"
        "#,
        )
        .unwrap()
    }

    #[test]
    fn order_and_conditions() {
        let monday_9 = NaiveDate::from_ymd_opt(2026, 12, 14)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        let d = plan_at(&cfg(), monday_9, &|_| false);
        let ids: Vec<_> = d.iter().map(|d| (d.space.as_str(), d.start)).collect();
        assert_eq!(ids, vec![("first", true), ("drive", false), ("late", true)]);

        let sunday = NaiveDate::from_ymd_opt(2026, 12, 13)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        assert!(!plan_at(&cfg(), sunday, &|_| true)[0].start);
        let monday_night = NaiveDate::from_ymd_opt(2026, 12, 14)
            .unwrap()
            .and_hms_opt(23, 0, 0)
            .unwrap();
        assert!(!plan_at(&cfg(), monday_night, &|_| true)[0].start);

        let mut c = cfg();
        c.settings.startup.on_app_start = OnAppStart::Nothing;
        assert!(plan_at(&c, monday_9, &|_| true).is_empty());
    }
}
