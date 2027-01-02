//! Where the config lives and how it is read and written.
//!
//! Home: `AGENTDECK_HOME`, else `<Documents>\AgentDeck`.
//! Every save: validate → backup the previous file → write temp → rename.

use crate::model::Config;
use crate::validate::{validate, Problem};
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CONFIG_FILE: &str = "agentdeck.toml";
pub const MAX_BACKUPS: usize = 20;
const AGENTS_MD: &str = include_str!("home_agents.md");

#[derive(Debug, Clone)]
pub struct Home {
    /// This PC's AgentDeck folder: state, logs, backups, the schema (never shared between PCs).
    pub dir: PathBuf,
    /// A folder kept in sync between PCs (OneDrive, a git repository…) that holds the config
    /// file, the themes and the templates instead of `dir`. See `agentdeck sync`.
    pub sync: Option<PathBuf>,
}

/// The file that says which folder is synced: in this PC's local app data, so it is never synced
/// itself (each PC has its own path to the shared folder).
pub fn sync_pointer() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("AgentDeck").join("sync.txt"))
}

/// The synced folder a pointer file names, if there is one and it is a folder.
pub fn read_sync_pointer(pointer: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(pointer).ok()?;
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    let p = PathBuf::from(crate::util::expand(line));
    p.is_dir().then_some(p)
}

/// AgentDeck's own folder: Documents\AgentDeck on Windows (where people find and back it up),
/// ~/.config/agentdeck on Linux, ~/Library/Application Support/AgentDeck on macOS.
pub(crate) fn default_dir() -> Result<PathBuf> {
    if cfg!(windows) {
        let docs = dirs::document_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Documents")))
            .context("could not find the Documents folder; set AGENTDECK_HOME")?;
        return Ok(docs.join("AgentDeck"));
    }
    let base = dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .context("could not find the config folder; set AGENTDECK_HOME")?;
    Ok(base.join(if cfg!(target_os = "macos") {
        "AgentDeck"
    } else {
        "agentdeck"
    }))
}

impl Home {
    /// Resolve the home folder (does not create it).
    pub fn locate() -> Result<Home> {
        if let Ok(p) = std::env::var("AGENTDECK_HOME") {
            if !p.trim().is_empty() {
                // a folder chosen on purpose (a test, a scratch copy): nothing synced
                return Ok(Home {
                    dir: PathBuf::from(crate::util::expand(&p)),
                    sync: None,
                });
            }
        }
        Ok(Home {
            dir: default_dir()?,
            sync: sync_pointer().and_then(|p| read_sync_pointer(&p)),
        })
    }

    pub fn at(dir: impl Into<PathBuf>) -> Home {
        Home {
            dir: dir.into(),
            sync: None,
        }
    }

    /// The home at `dir` as `locate` would make it: with its synced config folder when `dir` is
    /// AgentDeck's own folder and config sync is on. The host, the phone page and others are
    /// handed only the folder; with `at` they read the copy left behind when sync was turned on.
    pub fn found_at(dir: impl Into<PathBuf>) -> Home {
        let dir = dir.into();
        match Home::locate() {
            Ok(h) if h.dir == dir => h,
            _ => Home::at(dir),
        }
    }

    /// The folder that holds the config file, the themes and the templates: the synced folder
    /// when there is one, else `dir`.
    pub fn shared_dir(&self) -> &Path {
        self.sync.as_deref().unwrap_or(&self.dir)
    }

    pub fn config_path(&self) -> PathBuf {
        self.shared_dir().join(CONFIG_FILE)
    }
    pub fn error_path(&self) -> PathBuf {
        self.shared_dir().join(format!("{CONFIG_FILE}.error"))
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.dir.join("backups")
    }
    pub fn schema_dir(&self) -> PathBuf {
        self.dir.join("schema")
    }
    pub fn themes_dir(&self) -> PathBuf {
        self.shared_dir().join("themes")
    }

    /// Create the folder, its AGENTS.md and schemas. Creates an empty config if none exists.
    pub fn ensure(&self) -> Result<()> {
        fs::create_dir_all(&self.dir)
            .with_context(|| format!("creating {}", self.dir.display()))?;
        fs::create_dir_all(self.shared_dir())
            .with_context(|| format!("creating {}", self.shared_dir().display()))?;
        fs::create_dir_all(self.themes_dir())?;
        self.write_support_files()?;
        if !self.config_path().exists() {
            write_atomic(&self.config_path(), &render(&Config::default())?)?;
        }
        let state = self.dir.join("state");
        fs::create_dir_all(&state)?;
        crate::util::only_mine(&state, 0o700);
        Ok(())
    }

    /// AGENTS.md (always rewritten) and schema/*.json.
    pub fn write_support_files(&self) -> Result<()> {
        fs::create_dir_all(self.schema_dir())?;
        write_if_changed(&self.dir.join("AGENTS.md"), AGENTS_MD)?;
        write_if_changed(
            &self.schema_dir().join("config.schema.json"),
            &crate::schema::config_schema_json(),
        )?;
        write_if_changed(
            &self.schema_dir().join("theme.schema.json"),
            &crate::theme::schema_json(),
        )?;
        Ok(())
    }

    /// Load and validate. A missing file is an empty config.
    /// On failure writes `agentdeck.toml.error`; on success removes it.
    pub fn load(&self) -> Result<Config> {
        let path = self.config_path();
        if !path.exists() {
            return Ok(Config::default());
        }
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        match parse_and_validate(&text) {
            Ok(cfg) => {
                let _ = fs::remove_file(self.error_path());
                Ok(cfg)
            }
            Err(e) => {
                let _ = fs::write(self.error_path(), format!("{e:#}\n"));
                Err(e.context(format!("{} is invalid", path.display())))
            }
        }
    }

    /// Wait for the right to change the settings. Hold it from before [`Home::load`] until after
    /// [`Home::save`]: two writers that each load, change and save lose one's change without it.
    pub fn lock(&self) -> Result<ConfigLock> {
        let dir = self.dir.join("state");
        fs::create_dir_all(&dir)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("config.lock"))
            .context("opening the settings lock")?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(ConfigLock(file)),
                Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                Err(fs::TryLockError::WouldBlock) => {
                    bail!("something else is changing the settings; try again")
                }
                Err(fs::TryLockError::Error(e)) => return Err(e).context("locking the settings"),
            }
        }
    }

    /// Validate, back up the current file, write atomically, refresh support files.
    pub fn save(&self, cfg: &Config) -> Result<()> {
        let mut applied = cfg.clone();
        applied.apply_machines();
        let cfg = &applied;
        let problems = validate(cfg);
        if !problems.is_empty() {
            bail!(ProblemsError(problems));
        }
        fs::create_dir_all(&self.dir)?;
        let path = self.config_path();
        if path.exists() {
            self.backup(&path)?;
        }
        write_atomic(&path, &render(cfg)?)?;
        let _ = fs::remove_file(self.error_path());
        self.write_support_files()?;
        Ok(())
    }

    /// Folder of "ready" markers written by the window when a pane's output matches
    /// `ready.output`; the supervisor of a dependent pane waits for the marker.
    pub fn ready_dir(&self) -> PathBuf {
        self.dir.join("state").join("ready")
    }

    /// Plan limits of each Claude session (`<session id>.json`), saved by
    /// `agentdeck statusline` and shown in the window's bottom bar.
    pub fn claude_limits_dir(&self) -> PathBuf {
        self.dir.join("state").join("claude-limits")
    }

    /// The session `agentdeck statusline` last saw in console `target` (see
    /// `console_session_file`), if it saved one.
    pub fn console_session(&self, target: &str) -> Option<(String, std::time::SystemTime)> {
        let f = self.claude_limits_dir().join(console_session_file(target)?);
        let when = std::fs::metadata(&f).and_then(|m| m.modified()).ok()?;
        let id = std::fs::read_to_string(f).ok()?.trim().to_string();
        let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        ok.then_some((id, when))
    }

    pub fn ready_marker(&self, target: &str) -> PathBuf {
        self.ready_dir().join(target.replace('/', "__"))
    }

    /// Present while the connection of `space/pane` (ssh that survives drops, a port forward)
    /// is down and its supervisor is getting it back.
    pub fn link_down_marker(&self, target: &str) -> Option<PathBuf> {
        let (space, pane) = target.split_once('/')?;
        Some(
            self.ready_dir()
                .join(crate::supervise::link_down_name(space, pane)),
        )
    }

    /// Where the window answers a Snapshot request.
    pub fn output_snapshot(&self, target: &str) -> PathBuf {
        self.dir
            .join("state")
            .join("output")
            .join(format!("{}.txt", target.replace('/', "__")))
    }

    /// Ask a running window to do something (the CLI uses this for embedded panes).
    pub fn push_request(&self, req: &Request) -> Result<()> {
        let dir = self.dir.join("state").join("requests");
        fs::create_dir_all(&dir)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = dir.join(format!("{now}.tmp"));
        fs::write(&tmp, serde_json::to_string(req)?)?;
        fs::rename(&tmp, dir.join(format!("{now}.json")))?;
        Ok(())
    }

    /// Requests waiting for the window, oldest first (removed as they are read).
    pub fn take_requests(&self) -> Vec<Request> {
        let dir = self.dir.join("state").join("requests");
        let Ok(rd) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let all: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        // a request whose writing was cut short (a crash) never becomes .json: gone after a minute
        for p in all
            .iter()
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("tmp"))
        {
            let old = fs::metadata(p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(60));
            if old {
                let _ = fs::remove_file(p);
            }
        }
        let mut files: Vec<PathBuf> = all
            .into_iter()
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json"))
            .collect();
        files.sort();
        files
            .into_iter()
            .filter_map(|p| {
                let r = fs::read_to_string(&p)
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok());
                let _ = fs::remove_file(&p);
                r
            })
            .collect()
    }

    /// Panes that were running, saved by the app for `on_app_start = "restore"`.
    pub fn save_running(&self, targets: &[String]) -> Result<()> {
        let p = self.dir.join("state.json");
        let text = serde_json::to_string_pretty(&serde_json::json!({ "running": targets }))?;
        write_if_changed(&p, &text)
    }

    pub fn load_running(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("state.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| serde_json::from_value(v["running"].clone()).ok())
            .unwrap_or_default()
    }

    fn backup(&self, path: &Path) -> Result<()> {
        let dir = self.backups_dir();
        fs::create_dir_all(&dir)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let copy = dir.join(format!("agentdeck-{now}.toml"));
        fs::copy(path, &copy)?;
        crate::util::only_mine(&copy, 0o600);
        let mut files: Vec<PathBuf> = fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("agentdeck-") && n.ends_with(".toml"))
            })
            .collect();
        files.sort();
        while files.len() > MAX_BACKUPS {
            let _ = fs::remove_file(files.remove(0));
        }
        Ok(())
    }
}

/// The right to change the settings (see [`Home::lock`]); let go when dropped.
pub struct ConfigLock(#[allow(dead_code)] fs::File);

/// Something the CLI asks the open window to do.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Request {
    Start {
        target: String,
        autostart_only: bool,
    },
    Stop {
        target: String,
        /// Close right away, without asking with Ctrl+C first.
        #[serde(default)]
        force: bool,
    },
    Show {
        target: String,
    },
    /// Write the last `lines` lines of an embedded pane to `output_snapshot(target)`.
    Snapshot {
        target: String,
        lines: usize,
    },
    /// Open a browser tab in a space (`id`: the name it gets, "space/…", when free); `show`
    /// brings it to the front.
    BrowserOpen {
        space: String,
        url: String,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        show: bool,
    },
    /// End a pane's console and start it again in its tab.
    Restart {
        target: String,
    },
    /// Write what each agent console has used (tokens, cost, plan limits) to state/usage.json:
    /// only the window reads that.
    Usage,
    /// Show these consoles of a space together (columns of "space/pane" targets), starting the
    /// ones that aren't open; no columns: no split. Weights as `split::Sizes` has them.
    Split {
        space: String,
        columns: Vec<Vec<String>>,
        #[serde(default)]
        widths: Vec<f32>,
        #[serde(default)]
        heights: Vec<Vec<f32>>,
    },
    /// Put a console in a window of its own.
    PopOut {
        target: String,
    },
    /// Run an agent's installer (`sign_in` None) or one of its ways of signing in, in the
    /// "Set up your agents" card. Names only: the commands are the window's own.
    AgentSetup {
        agent: String,
        #[serde(default)]
        method: Option<String>,
        #[serde(default)]
        sign_in: Option<usize>,
    },
    BrowserClose {
        id: String,
    },
}

/// Parse TOML text into a validated Config.
pub fn parse_and_validate(text: &str) -> Result<Config> {
    let mut cfg: Config = toml::from_str(text).map_err(|e| anyhow::anyhow!("{e}"))?;
    cfg.apply_machines();
    let problems = validate(&cfg);
    if !problems.is_empty() {
        bail!(ProblemsError(problems));
    }
    Ok(cfg)
}

pub fn render(cfg: &Config) -> Result<String> {
    let body = toml::to_string_pretty(cfg)?;
    Ok(format!(
        "# AgentDeck configuration — https://github.com/gerardogrimaldi/AgentDeck/blob/main/docs/CONFIG.md\n\
         # Edited by the AgentDeck app/CLI; hand edits are fine (they are validated on load).\n\n{body}"
    ))
}

pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<()> {
    // a name of its own: writers at once must not take each other's half-written file
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{n}.tmp", std::process::id()));
    fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

fn write_if_changed(path: &Path, text: &str) -> Result<()> {
    if fs::read_to_string(path).ok().as_deref() != Some(text) {
        fs::write(path, text).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// A list of validation problems as one error.
#[derive(Debug)]
pub struct ProblemsError(pub Vec<Problem>);

impl std::fmt::Display for ProblemsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "{} problem(s):", self.0.len())?;
        for p in &self.0 {
            writeln!(f, "  - {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ProblemsError {}

/// File name (in the Claude limits folder) for the session of console `space/pane`; None for
/// a name that isn't a console's.
pub fn console_session_file(target: &str) -> Option<String> {
    let (space, pane) = target.split_once('/')?;
    let part = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
            && !p.starts_with('.')
    };
    (part(space) && part(pane)).then(|| format!("console~{space}~{pane}.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn temp_home(name: &str) -> Home {
        let d = std::env::temp_dir().join(format!("agentdeck-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        Home::at(d)
    }

    #[test]
    fn a_pane_follows_its_saved_machine() {
        let mut c = parse_and_validate(
            r#"
version = 1
[[machines]]
id = "box"
ssh = "me@box"
port = 2222
keep = true
[[spaces]]
id = "s"
[[spaces.panes]]
id = "p"
kind = "console"
[spaces.panes.remote]
machine = "box"
"#,
        )
        .unwrap();
        let r = |c: &Config| c.spaces[0].panes[0].remote.clone().unwrap();
        assert_eq!(r(&c).ssh.as_deref(), Some("me@box"));
        assert!(r(&c).persist && r(&c).port == Some(2222));
        c.machines[0].ssh = "me@other".into();
        c.apply_machines();
        assert_eq!(r(&c).ssh.as_deref(), Some("me@other"));
        // removed: the pane keeps its connection and no longer names it
        c.remove_machine("box");
        assert_eq!(r(&c).ssh.as_deref(), Some("me@other"));
        assert_eq!(r(&c).machine, None);
        assert!(validate(&c).is_empty());
        c.spaces[0].panes[0].remote.as_mut().unwrap().machine = Some("gone".into());
        assert!(!validate(&c).is_empty());
    }

    #[test]
    fn writers_at_once_lose_nothing() {
        let home = temp_home("turns");
        home.save(&Config::default()).unwrap();
        std::thread::scope(|s| {
            for i in 0..12 {
                let home = &home;
                s.spawn(move || {
                    let _lock = home.lock().unwrap();
                    let mut c = home.load().unwrap();
                    c.spaces.push(crate::model::Space {
                        id: format!("s{i}"),
                        ..Default::default()
                    });
                    home.save(&c).unwrap();
                });
            }
        });
        assert_eq!(home.load().unwrap().spaces.len(), 12);
        let _ = fs::remove_dir_all(&home.dir);
    }

    #[test]
    fn roundtrip_backup_and_reject_invalid() {
        let h = temp_home("rt");
        h.ensure().unwrap();
        assert!(h.dir.join("AGENTS.md").exists());
        assert!(h.schema_dir().join("config.schema.json").exists());

        let mut c = h.load().unwrap();
        c.spaces.push(Space {
            id: "s".into(),
            ..Default::default()
        });
        for _ in 0..(MAX_BACKUPS + 3) {
            h.save(&c).unwrap();
        }
        assert_eq!(h.load().unwrap(), c);
        assert!(fs::read_dir(h.backups_dir()).unwrap().count() <= MAX_BACKUPS);

        let mut bad = c.clone();
        bad.spaces.push(Space {
            id: "s".into(),
            ..Default::default()
        }); // duplicate
        assert!(h.save(&bad).is_err());
        assert_eq!(h.load().unwrap(), c, "invalid save must not touch the file");

        fs::write(h.config_path(), "spaces = 3").unwrap();
        assert!(h.load().is_err());
        assert!(h.error_path().exists());
        let _ = fs::remove_dir_all(&h.dir);
    }
}
