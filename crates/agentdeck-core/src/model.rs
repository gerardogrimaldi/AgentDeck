//! The configuration model. Mirrors docs/CONFIG.md and docs/STARTUP.md.
//! Every field has a serde default so a minimal file is valid; defaults are
//! skipped when saving so files stay short and readable.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CONFIG_VERSION: u32 = 1;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

// ---------------------------------------------------------------- root

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// File format version.
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub settings: Settings,
    /// Named sets of environment variables, merged into panes that use `profile = "<name>"`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, BTreeMap<String, String>>,
    /// Saved git logins (name → identity), to give to spaces with one click (the Logins window).
    /// A space keeps its own copy in `git_identity`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub git_logins: BTreeMap<String, GitIdentity>,
    /// Other machines reached over SSH, saved once. A pane names one with `remote.machine`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<Machine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spaces: Vec<Space>,
}

/// A saved machine. No passwords or keys are stored: ssh signs in as it does in a terminal.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    /// Short slug, unique: lowercase letters, digits, '-' and '_'.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// SSH destination: a host from ~/.ssh/config, or user@host.
    pub ssh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Private key file (ssh -i).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Folder new consoles start in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Keep its consoles running in tmux on the machine when the connection drops.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
}

impl Machine {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }

    /// The connection of a console on this machine, in its folder.
    pub fn remote(&self) -> Remote {
        Remote {
            machine: Some(self.id.clone()),
            ssh: Some(self.ssh.clone()),
            port: self.port,
            identity: self.identity.clone(),
            dir: self.dir.clone(),
            persist: self.keep,
            ..Default::default()
        }
    }
}

fn default_version() -> u32 {
    CONFIG_VERSION
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: CONFIG_VERSION,
            settings: Settings::default(),
            profiles: BTreeMap::new(),
            git_logins: BTreeMap::new(),
            machines: Vec::new(),
            spaces: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------- settings

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Settings {
    /// Theme name (file in themes/).
    pub theme: String,
    /// Follow Windows' light or dark app mode: `theme_light` in light mode, `theme_dark` in
    /// dark mode (each falls back to `theme` when empty).
    #[serde(skip_serializing_if = "is_default")]
    pub theme_auto: bool,
    /// The theme for dark mode when `theme_auto` is on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub theme_dark: String,
    /// The theme for light mode when `theme_auto` is on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub theme_light: String,
    /// Shell for console panes without a command: pwsh | powershell | cmd | bash | login | <path>.
    /// `login` is the person's login shell ($SHELL), the default on Linux and macOS.
    pub default_shell: String,
    /// Where panes open by default.
    pub open_in: OpenIn,
    #[serde(skip_serializing_if = "is_default")]
    pub startup: AppStartup,
    #[serde(skip_serializing_if = "is_default")]
    pub updates: Updates,
    /// Key that shows or hides AgentDeck from anywhere, like "ctrl+alt+space" or "ctrl+alt+a".
    /// Empty = none.
    #[serde(skip_serializing_if = "is_default_hotkey")]
    pub hotkey: String,
    /// Keyboard shortcuts of the window by action, like `next_tab = "Ctrl+J"`; only the ones you
    /// change need listing, and an empty text turns one off. The actions and their defaults are in
    /// the manual ("Keyboard shortcuts").
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, String>,
    /// The inbox button of the top bar opens the board (every console in columns) instead of the
    /// list. The board is also on Ctrl+Shift+B.
    #[serde(skip_serializing_if = "is_default")]
    pub inbox_as_board: bool,
    /// Your own entries of the "+" menu, after the usual three (Claude Code, Terminal and SSH):
    /// each makes a pane in one click (a label, an icon and what it makes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quick_add: Vec<QuickItem>,
    /// Run the window's consoles in a small background process, so they can keep running
    /// while AgentDeck restarts for an update (it asks first).
    #[serde(skip_serializing_if = "is_true")]
    pub background_consoles: bool,
    /// Ctrl + mouse wheel over a console makes its text bigger or smaller.
    #[serde(skip_serializing_if = "is_true")]
    pub ctrl_wheel_zoom: bool,
    /// Ctrl+click on a file in a console opens it in the editor (below) at its line (when
    /// installed); false = the Windows default app.
    #[serde(skip_serializing_if = "is_true")]
    pub open_files_in_vscode: bool,
    /// The code editor files and folders open in: "code" (VS Code), "cursor", "windsurf",
    /// "zed", or your own command with {file}, {line} and {folder} ("rscode {file}").
    #[serde(skip_serializing_if = "is_vscode")]
    pub editor: String,
    /// Ctrl+click on a script (.bat, .cmd, .ps1…) printed in a console: ask (a box: run it, open
    /// it in the editor, show it in its folder), or always do one of those.
    #[serde(skip_serializing_if = "is_default")]
    pub script_click: ScriptClick,
    /// Ctrl+click on a picture printed in a console: ask (a box: in a tab of AgentDeck, with its
    /// Windows app, or shown in its folder), or always do one of those.
    #[serde(skip_serializing_if = "is_default")]
    pub picture_click: PictureClick,
    /// Folders whose scripts Ctrl+click runs without asking ("Don't ask again for this folder").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trusted_script_folders: Vec<String>,
    /// Claude Code and Codex panes AgentDeck starts get AgentDeck's tools (its MCP server,
    /// unless already set up) and a note on the other consoles of their space, to read and
    /// restart them instead of running servers in their own shell.
    #[serde(skip_serializing_if = "is_true")]
    pub agents_know_space: bool,
    /// Start Claude Code panes with its debug log (`--debug-file`), kept in `logs/claude` of the
    /// config folder (the newest 10). The log can hold parts of your conversations.
    #[serde(skip_serializing_if = "is_default")]
    pub claude_debug_log: bool,
    /// What you call this PC's own Claude login (the one used without an account).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pc_claude_name: Option<String>,
    /// The same for this PC's own Codex login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pc_codex_name: Option<String>,
    /// The selected space's agents, MCP servers and skills at the bottom of the sidebar.
    #[serde(skip_serializing_if = "is_true")]
    pub sidebar_tools: bool,
    /// The phone page: a web page AgentDeck serves so a phone can watch and answer the consoles.
    #[serde(skip_serializing_if = "is_default")]
    pub phone: Phone,
    /// The bar under the consoles: the tab in front (agent, tokens, cost), git, this PC.
    #[serde(skip_serializing_if = "is_true")]
    pub bottom_bar: bool,
    /// How long the mouse rests on something before its hover card opens (the bottom bar's
    /// cards, tips), in milliseconds.
    pub hover_delay_ms: u32,
    /// What the bottom bar shows (each part on or off).
    #[serde(skip_serializing_if = "is_default")]
    pub bar: BarParts,
}

/// The parts of the bottom bar. All on by default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct BarParts {
    /// How full the agent's context is.
    pub context: bool,
    /// Tokens used and the share read from the cache.
    pub tokens: bool,
    /// Dollars (estimated from list prices). Off = tokens only, for subscriptions.
    pub dollars: bool,
    /// Plan use the agent reports (the 5-hour and weekly limits).
    pub plan: bool,
    /// The space's branch and changed files.
    pub git: bool,
    /// What the agents used today.
    pub today: bool,
    /// CPU and memory: the console in front, and this PC.
    pub load: bool,
    /// What the agent meter shows: "5h" (the plan's 5-hour window), "week" or "context".
    /// A click on the meter rolls it to the next one and saves it here.
    pub meter: String,
    /// What the cost chip shows: "session" or "today" (a click on it switches and saves).
    pub cost: String,
}

impl Default for BarParts {
    fn default() -> Self {
        BarParts {
            context: true,
            tokens: true,
            dollars: true,
            plan: true,
            git: true,
            today: true,
            load: true,
            meter: "5h".into(),
            cost: "session".into(),
        }
    }
}

pub const DEFAULT_HOTKEY: &str = "ctrl+alt+space";

fn is_default_hotkey(v: &String) -> bool {
    v == DEFAULT_HOTKEY
}

fn is_true(v: &bool) -> bool {
    *v
}

/// Updates from GitHub Releases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Updates {
    /// Look for a new version when the window opens (at most once a day).
    pub check_on_start: bool,
    /// Download and install it without asking (it takes effect on the next restart).
    pub auto_install: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            check_on_start: true,
            auto_install: false,
        }
    }
}

fn is_vscode(s: &String) -> bool {
    s == "code" || s.is_empty()
}

impl Settings {
    /// The theme to show: with `theme_auto` on and the system mode known (`light`), the
    /// light or dark one; otherwise (or when that one is empty) `theme`.
    pub fn active_theme(&self, light: Option<bool>) -> &str {
        let pick = match (self.theme_auto, light) {
            (true, Some(true)) => self.theme_light.as_str(),
            (true, Some(false)) => self.theme_dark.as_str(),
            _ => "",
        };
        if pick.is_empty() {
            &self.theme
        } else {
            pick
        }
    }
    /// Make `name` the theme in use: with `theme_auto` on and the mode known, for that mode
    /// only (the other mode keeps its theme).
    pub fn use_theme(&mut self, name: &str, light: Option<bool>) {
        match (self.theme_auto, light) {
            (true, Some(true)) => self.theme_light = name.into(),
            (true, Some(false)) => self.theme_dark = name.into(),
            _ => self.theme = name.into(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "default".into(),
            theme_auto: false,
            theme_dark: String::new(),
            theme_light: String::new(),
            default_shell: if cfg!(windows) { "powershell" } else { "login" }.into(),
            open_in: OpenIn::Embedded,
            startup: AppStartup::default(),
            updates: Updates::default(),
            background_consoles: true,
            ctrl_wheel_zoom: true,
            open_files_in_vscode: true,
            editor: "code".into(),
            script_click: ScriptClick::default(),
            picture_click: PictureClick::default(),
            trusted_script_folders: Vec::new(),
            agents_know_space: true,
            claude_debug_log: false,
            pc_claude_name: None,
            pc_codex_name: None,
            sidebar_tools: true,
            bottom_bar: true,
            hover_delay_ms: 300,
            bar: BarParts::default(),
            phone: Phone::default(),
            hotkey: DEFAULT_HOTKEY.into(),
            shortcuts: BTreeMap::new(),
            quick_add: Vec::new(),
            inbox_as_board: false,
        }
    }
}

/// The phone page. Off until you turn it on; a phone pairs once with a QR code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Phone {
    /// Serve the phone page (from the background process that keeps the consoles).
    pub enabled: bool,
    /// Which network it listens on.
    pub network: PhoneNetwork,
    /// The port.
    pub port: u16,
    /// Listen on exactly these addresses instead of `network` (for testing; like "127.0.0.1").
    pub bind: Vec<String>,
    /// Also reach the page from anywhere with no VPN on the phone, through Tailscale Funnel
    /// (`https://<this PC's Tailscale name>`). Needs HTTPS over Tailscale. Phones can't pair
    /// there, only use it once paired at home or over Tailscale.
    pub public: bool,
    /// Turn `public` off by itself after this many hours (0 = leave it on).
    pub public_hours: u32,
    /// Over the public address phones can only watch: no typing, pictures or restarts.
    pub public_read_only: bool,
    /// Spaces ("space") and consoles ("space/pane") that don't send notifications to phones.
    pub mute: Vec<String>,
}

impl Default for Phone {
    fn default() -> Self {
        Phone {
            enabled: false,
            network: PhoneNetwork::default(),
            port: 7878,
            bind: Vec::new(),
            public: false,
            public_hours: 4,
            public_read_only: false,
            mute: Vec::new(),
        }
    }
}

/// What Ctrl+click on a picture in a console does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PictureClick {
    /// A box asks: a tab of AgentDeck, its Windows app, or its folder.
    #[default]
    Ask,
    /// In a tab of the console's space, inside AgentDeck.
    Tab,
    /// With its Windows app (Photos…).
    App,
    /// Shown selected in Explorer.
    Folder,
}

/// What Ctrl+click on a script in a console does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ScriptClick {
    /// A box asks: run it, open it in the editor, or show it in its folder.
    #[default]
    Ask,
    /// Open it in the editor (to read it).
    Editor,
    /// Show it selected in Explorer.
    Folder,
    /// Run it, as a double-click in Explorer would.
    Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PhoneNetwork {
    /// Only this PC's Tailscale address: your own devices, from anywhere, encrypted.
    #[default]
    Tailscale,
    /// Only this PC's address on the local network (plain HTTP: anyone on that Wi-Fi can see
    /// the traffic).
    Lan,
    /// Both of them.
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OpenIn {
    /// A terminal tab inside the AgentDeck window (ends when the window closes).
    #[default]
    Embedded,
    /// A colored Windows Terminal tab (keeps running when the window closes).
    WindowsTerminal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct AppStartup {
    /// Start AgentDeck when you log in to Windows (per user, no admin).
    pub launch_with_windows: bool,
    /// Start in the tray instead of showing the window.
    pub start_minimized: bool,
    pub on_app_start: OnAppStart,
    pub on_app_close: OnAppClose,
    /// The window's × hides AgentDeck to the tray instead of closing it (Quit in the tray
    /// menu closes it).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub close_to_tray: bool,
    /// Wait this long after the app starts before starting anything ("0s", "30s", "2m").
    pub startup_delay: String,
    /// How many panes may be starting at the same time.
    pub max_parallel_starts: u32,
}

impl Default for AppStartup {
    fn default() -> Self {
        AppStartup {
            launch_with_windows: false,
            start_minimized: false,
            on_app_start: OnAppStart::Autostart,
            on_app_close: OnAppClose::Ask,
            close_to_tray: false,
            startup_delay: "0s".into(),
            max_parallel_starts: 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnAppStart {
    /// Open the window, start nothing.
    Nothing,
    /// Start spaces and panes marked autostart.
    #[default]
    Autostart,
    /// Start exactly what was running when the app last closed.
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnAppClose {
    KeepRunning,
    StopAll,
    #[default]
    Ask,
}

// ---------------------------------------------------------------- space

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Space {
    /// Short slug, unique: lowercase letters, digits, '-' and '_'.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// "#RRGGBB" or "#RRGGBBAA".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Default working directory for its panes. `~` and `%VAR%` are expanded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Font size of this space's terminals (points). Empty = the theme's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub startup: SpaceStartup,
    /// The agent account of this space: a profile (a named set of environment variables, e.g.
    /// `CLAUDE_CONFIG_DIR` for a Claude login and `CODEX_HOME` for a Codex one) that all its panes
    /// use unless a pane names its own `profile`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Who commits and pushes from this space: set for every program run in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_identity: Option<GitIdentity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panes: Vec<Pane>,
    /// Set when this space is a task: a git worktree of another space's repo, on its own
    /// branch, shown nested under that space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskInfo>,
}

/// The git identity of a space. Every field is optional; only what is set is applied.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GitIdentity {
    /// Name on commits (`GIT_AUTHOR_NAME` and `GIT_COMMITTER_NAME`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Email on commits (`GIT_AUTHOR_EMAIL` and `GIT_COMMITTER_EMAIL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Private key file git uses over SSH (`GIT_SSH_COMMAND=ssh -i … -o IdentitiesOnly=yes`).
    /// `~` and `%VAR%` are expanded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_key: Option<String>,
    /// Folder of the GitHub CLI login to use (`GH_CONFIG_DIR`): `gh auth login` once with this
    /// variable set, and `gh` in this space acts as that account. `~` and `%VAR%` are expanded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gh_config: Option<String>,
    /// The picture shown beside the account: one of `ACCOUNT_ICONS` (none: a person). It only
    /// tells accounts apart: git gets nothing from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// The pictures a saved Git account can be given.
pub const ACCOUNT_ICONS: &[&str] = &["person", "work", "home", "star", "heart"];

impl GitIdentity {
    /// The copy a space gets: the picture stays with the saved account.
    pub fn for_space(&self) -> GitIdentity {
        GitIdentity {
            icon: None,
            ..self.clone()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.name.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.email.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.ssh_key.as_deref().is_none_or(|s| s.trim().is_empty())
            && self
                .gh_config
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
    }
}

/// A task space: where its worktree came from.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskInfo {
    /// The space whose repo it branched from.
    pub parent: String,
    /// Its branch, e.g. "task/fix-login".
    pub branch: String,
    /// The branch it started from (and merges back into), e.g. "main".
    pub base: String,
    /// The repository it is a worktree of (its folder). Left out for tasks made before a space
    /// could hold several repos: those use their space's own repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
}

impl Space {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }
    /// The space this one is a task of, if it is one.
    pub fn parent(&self) -> Option<&str> {
        self.task.as_ref().map(|t| t.parent.as_str())
    }
    pub fn pane(&self, id: &str) -> Option<&Pane> {
        self.panes.iter().find(|p| p.id == id)
    }

    pub fn pane_mut(&mut self, id: &str) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct SpaceStartup {
    /// Start this space when the app starts (with on_app_start = autostart).
    pub autostart: bool,
    pub on_open: OnOpen,
    pub on_close: OnClose,
    /// Lower starts first among autostarted spaces.
    pub order: i32,
    pub delay: String,
    /// Only autostart inside this day/hour window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    /// Skip silently if this path does not exist (e.g. an unplugged drive).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when_path_exists: Option<String>,
}

impl Default for SpaceStartup {
    fn default() -> Self {
        SpaceStartup {
            autostart: false,
            on_open: OnOpen::Nothing,
            on_close: OnClose::Keep,
            order: 0,
            delay: "0s".into(),
            when: None,
            when_path_exists: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnOpen {
    #[default]
    Nothing,
    AutostartPanes,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnClose {
    #[default]
    Keep,
    StopServers,
    StopAll,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// mon tue wed thu fri sat sun. Empty = every day.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<String>,
    /// "HH:MM-HH:MM" (may cross midnight).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<String>,
}

// ---------------------------------------------------------------- pane

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pane {
    /// Short slug, unique within its space.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub kind: PaneKind,
    /// Working directory; defaults to the space folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Program and arguments. Mutually exclusive with `agent` (except agent.kind = custom).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Agent>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// NAME = "secret:<credential name>" — read from Windows Credential Manager at launch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env_from: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<OpenIn>,
    /// Font size of this pane's terminal (points). Empty = the space's, then the theme's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    /// Font of this pane's terminal (an installed font name). Empty = the theme's console font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Run this pane on another machine over SSH, or inside WSL, instead of on Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<Remote>,
    /// A port forward kept running (`ssh -N -L`): a port of this PC that reaches a port on another
    /// machine, like the dev server of a VPS as localhost here. The command is made from this, so
    /// the pane has no `command`, `agent` or `remote` of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<Forward>,
    /// The page a browser pane (`kind = "web"`) opens, e.g. "http://localhost:3000".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub startup: PaneStartup,
}

/// Where a pane runs when it isn't a local Windows process. Set one of `ssh`, `wsl`, `docker`.
/// The pane's command (or agent) runs there; a console pane opens a login shell there.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Remote {
    /// A saved machine (`[[machines]]` id). Its address, port and key are copied here when the
    /// config is read or saved, so changing the machine changes every pane on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// SSH only: a tmux session that is already on the server, to attach to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<String>,
    /// SSH destination: a host from ~/.ssh/config, or user@host. Uses Windows' ssh.exe,
    /// so keys, agents and ~/.ssh/config work as they do in a terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Private key file (ssh -i).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// WSL distribution, e.g. "Ubuntu". Empty = the default distribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wsl: Option<String>,
    /// Docker container (name or id) to run in, with `docker exec`. It must be running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docker: Option<String>,
    /// Folder on the remote side to start in. For WSL, empty = the space folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// SSH only: keep what runs on the server alive when the connection drops. It runs inside
    /// `tmux` there (tmux must be installed on the server) and connecting again attaches to the same
    /// session, so a laptop that sleeps loses the link but not the work. AgentDeck reconnects by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub persist: bool,
    /// The tmux session name for `persist`: made from the space and the pane when the pane is run.
    #[serde(skip)]
    pub session: String,
}

impl Remote {
    /// Short label: "ssh host", "docker web" or "WSL Ubuntu".
    pub fn label(&self) -> String {
        if let Some(c) = &self.docker {
            return format!("docker {c}");
        }
        match (&self.ssh, &self.wsl) {
            (Some(h), _) => format!("ssh {h}"),
            (None, Some(d)) if !d.is_empty() => format!("WSL {d}"),
            _ => "WSL".into(),
        }
    }
}

impl Pane {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.id)
    }

    /// Whether stopping or closing it asks with Ctrl+C first. Not a plain shell, which ignores
    /// it; and not a console kept in tmux on the server, where the key would reach the program
    /// there: ending the connection is enough, and the program carries on.
    pub fn stops_with_ctrl_c(&self) -> bool {
        self.startup.stop_signal != StopSignal::Kill
            && !self.is_plain_shell()
            && !self.remote.as_ref().is_some_and(|r| r.persist)
    }

    /// A console that is just an interactive shell on this PC (no command, or a shell with
    /// only options, like `powershell -NoLogo`). Ctrl+C at its prompt doesn't end it, so
    /// closing it shouldn't wait for that: it closes at once, like a Windows Terminal tab.
    pub fn is_plain_shell(&self) -> bool {
        if self.kind != PaneKind::Console
            || self.agent.is_some()
            || self.remote.is_some()
            || self.forward.is_some()
        {
            return false;
        }
        let Some(cmd) = self.command.as_ref().filter(|c| !c.is_empty()) else {
            return true;
        };
        // the program's name, whichever separators the path uses (a config written on Windows
        // can be read on Linux or macOS): C:\Windows\System32\cmd.exe and /bin/bash alike
        let file = cmd[0].rsplit(['/', '\\']).next().unwrap_or_default();
        let prog = file
            .strip_suffix(".exe")
            .or_else(|| file.strip_suffix(".EXE"))
            .unwrap_or(file)
            .to_ascii_lowercase();
        const SHELLS: [&str; 9] = [
            "powershell",
            "pwsh",
            "cmd",
            "bash",
            "zsh",
            "sh",
            "fish",
            "nu",
            "wsl",
        ];
        // options only: a script or command to run makes it a program, not a shell
        const RUNS: [&str; 7] = [
            "-file",
            "-f",
            "-command",
            "-c",
            "-encodedcommand",
            "/c",
            "/k",
        ];
        SHELLS.contains(&prog.as_str())
            && cmd[1..].iter().all(|a| {
                (a.starts_with('-') || a.starts_with('/'))
                    && !RUNS.contains(&a.to_ascii_lowercase().as_str())
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PaneKind {
    #[default]
    Console,
    Agent,
    Server,
    /// A web page shown in a browser tab of the window (`url`); agents can drive it.
    Web,
}

/// A port forward over SSH.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Forward {
    /// Where to connect: `user@host`, or a name from your ssh config.
    pub ssh: String,
    /// The port on this PC: what runs on the other machine is then at `localhost:<local>`.
    pub local: u16,
    /// What it reaches, as the ssh server sees it: `localhost:5173`, or just `5173` (= localhost).
    pub remote: String,
    /// The ssh port, when it is not 22.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Private key file (ssh -i).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

impl Forward {
    /// The host and port `remote` stands for ("5173" is localhost:5173); None when it is not one.
    pub fn target(&self) -> Option<(String, u16)> {
        let r = self.remote.trim();
        let (host, port) = if let Some(rest) = r.strip_prefix('[') {
            let (h, p) = rest.split_once("]:")?;
            (format!("[{h}]"), p)
        } else if let Some((h, p)) = r.rsplit_once(':') {
            (h.to_string(), p)
        } else {
            ("localhost".to_string(), r)
        };
        let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
        let ok = !host.is_empty()
            && !host.starts_with('-')
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_[]:".contains(c));
        ok.then_some((host, port))
    }
}

/// The pane that keeps a forward running: starts with its space, starts again when the connection
/// drops, and is "ready" once the local port answers.
pub fn forward_pane(f: Forward) -> Pane {
    let mut p = Pane {
        id: format!("fwd-{}", f.local),
        name: Some(format!("port {} → {}", f.local, f.ssh)),
        kind: PaneKind::Server,
        ..Default::default()
    };
    p.startup.autostart = true;
    p.startup.restart = Restart::Always;
    p.startup.ready = Some(Ready {
        port: Some(f.local),
        ..Default::default()
    });
    p.forward = Some(f);
    p
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub kind: AgentKind,
    /// Path to the agent program when it isn't on PATH (default: claude / codex / ollama).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Session id (or name) to resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    /// Model name (required for ollama-claude).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Extra arguments passed to the agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AgentKind {
    #[default]
    Claude,
    Codex,
    /// `ollama launch claude --model <model> -- <flags>` (Claude Code on a local model).
    OllamaClaude,
    /// Uses `command` as given; marked as an agent for status.
    Custom,
}

// ---------------------------------------------------------------- pane startup

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct PaneStartup {
    /// Start when its space starts.
    pub autostart: bool,
    pub delay: String,
    /// Pane ids in the same space, or "space/pane".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// What dependencies must reach before this pane starts.
    pub wait_for: WaitFor,
    /// Give up waiting for dependencies after this long.
    pub timeout: String,
    /// When is this pane "ready". No check = ready as soon as it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<Ready>,
    pub restart: Restart,
    pub restart_delay: String,
    /// Multiply the restart delay by this after each consecutive crash (>= 1).
    pub restart_backoff: f64,
    /// Give up after this many restarts within restart_window.
    pub max_restarts: u32,
    pub restart_window: String,
    pub stop_signal: StopSignal,
    pub stop_timeout: String,
    /// One-shot command run before starting; must exit 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_start: Option<Vec<String>>,
    /// Events that raise a notification: crash, ready, exit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notify: Vec<String>,
}

impl Default for PaneStartup {
    fn default() -> Self {
        PaneStartup {
            autostart: false,
            delay: "0s".into(),
            depends_on: Vec::new(),
            wait_for: WaitFor::Ready,
            timeout: "60s".into(),
            ready: None,
            restart: Restart::Never,
            restart_delay: "2s".into(),
            restart_backoff: 2.0,
            max_restarts: 5,
            restart_window: "10m".into(),
            stop_signal: StopSignal::CtrlC,
            stop_timeout: "10s".into(),
            pre_start: None,
            notify: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum WaitFor {
    Started,
    #[default]
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    #[default]
    Never,
    OnFailure,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StopSignal {
    #[default]
    CtrlC,
    CtrlBreak,
    Kill,
}

/// Exactly one of the fields (status only together with url).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    /// TCP port on localhost accepts connections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// HTTP URL answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Expected HTTP status for url (default: any < 500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// Regex matched against the pane's output (needs the supervisor, milestone 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Consider ready after this long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<String>,
}

// ---------------------------------------------------------------- lookup helpers

/// What an entry of the "+" menu makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum QuickKind {
    /// A plain terminal (the default shell).
    #[default]
    Terminal,
    Claude,
    Codex,
    /// A program run in a pane: `command`.
    Command,
    /// A shell on the machine `ssh`.
    Ssh,
    /// A box to type the machine (`user@host`) in, then a shell on it.
    AskSsh,
}

/// The icons an entry can use.
pub const QUICK_ICONS: &[&str] = &[
    "claude",
    "codex",
    "ollama",
    "agent",
    "server",
    "shell",
    "terminal",
    "ssh",
    "git",
    "play",
    "check",
    "web",
    "antigravity",
    "gemini",
    "copilot",
    "opencode",
];

/// One entry of the "+" menu of a space (the tab bar's "+"): it makes a pane in one click.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuickItem {
    /// The name in the menu (and the new pane's name).
    pub label: String,
    /// What it makes.
    #[serde(default)]
    pub kind: QuickKind,
    /// An icon: claude, codex, ollama, agent, server, shell (or terminal), ssh, git, play.
    /// Default: the one that fits `kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// For `kind = "command"`: the program and its arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// For `kind = "ssh"`: the machine, like `dev@box` or a name from ~/.ssh/config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
}

impl QuickItem {
    /// The icon to draw: the chosen one, else the one for what it makes.
    pub fn icon_name(&self) -> &str {
        match self.icon.as_deref().filter(|i| !i.is_empty()) {
            Some(i) => i,
            None => match self.kind {
                QuickKind::Terminal => "shell",
                QuickKind::Claude => "claude",
                QuickKind::Codex => "codex",
                QuickKind::Command => "play",
                QuickKind::Ssh | QuickKind::AskSsh => "ssh",
            },
        }
    }
}

/// The three entries every "+" menu has: Claude Code, Terminal and an SSH box.
pub fn default_quick_items() -> Vec<QuickItem> {
    let item = |label: &str, kind: QuickKind| QuickItem {
        label: label.into(),
        kind,
        ..Default::default()
    };
    vec![
        item("Claude Code", QuickKind::Claude),
        item("Terminal", QuickKind::Terminal),
        item("SSH…", QuickKind::AskSsh),
    ]
}

/// The entries of the "+" menu: the three usual ones, then the ones in `settings.quick_add`.
pub fn quick_items(s: &Settings) -> Vec<QuickItem> {
    let mut v = default_quick_items();
    v.extend(s.quick_add.iter().cloned());
    v
}

impl Space {
    /// Add the pane an entry of the "+" menu makes, with an id that is free in the space. `host` is
    /// the machine typed for an `ask-ssh` entry. Returns the pane's id. The space's account and
    /// folder apply to it as they do to every pane.
    pub fn add_web_pane(&mut self, url: &str) -> String {
        let id = (1..)
            .map(|n| {
                if n == 1 {
                    "web".to_string()
                } else {
                    format!("web-{n}")
                }
            })
            .find(|id| self.pane(id).is_none())
            .unwrap_or_default();
        self.panes.push(Pane {
            id: id.clone(),
            kind: PaneKind::Web,
            url: Some(if url.trim().is_empty() {
                "about:blank".into()
            } else {
                url.trim().into()
            }),
            ..Pane::default()
        });
        id
    }

    /// An agent AgentDeck has no special handling for, run by its program.
    pub fn add_agent_pane(&mut self, name: &str, program: &str, icon: &str) -> String {
        let item = QuickItem {
            label: name.into(),
            kind: QuickKind::Command,
            command: vec![program.into()],
            ..Default::default()
        };
        let id = self.add_quick_pane(&item, "");
        if let Some(p) = self.panes.iter_mut().find(|p| p.id == id) {
            p.kind = PaneKind::Agent;
            p.agent = Some(Agent {
                kind: AgentKind::Custom,
                ..Default::default()
            });
            p.icon = Some(icon.into());
        }
        id
    }

    pub fn add_quick_pane(&mut self, item: &QuickItem, host: &str) -> String {
        let host = match item.kind {
            QuickKind::Ssh => item.ssh.clone().unwrap_or_default(),
            _ => host.to_string(),
        };
        let host = host.trim().to_string();
        let slug = |s: &str| -> String {
            s.chars()
                .map(|ch| if ch.is_alphanumeric() { ch } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .to_lowercase()
        };
        let base = match item.kind {
            QuickKind::Terminal => "terminal".to_string(),
            QuickKind::Claude => "claude".to_string(),
            QuickKind::Codex => "codex".to_string(),
            QuickKind::Ssh | QuickKind::AskSsh => format!("ssh-{}", slug(&host)),
            QuickKind::Command => {
                let s = slug(&item.label);
                if s.is_empty() {
                    "command".to_string()
                } else {
                    s
                }
            }
        };
        let name = match item.kind {
            QuickKind::Ssh | QuickKind::AskSsh => host.clone(),
            QuickKind::Terminal | QuickKind::Command => item.label.clone(),
            QuickKind::Claude => "Claude Code".to_string(),
            QuickKind::Codex => "Codex".to_string(),
        };
        let mut id = base.clone();
        let mut n = 1;
        while self.panes.iter().any(|p| p.id == id) {
            n += 1;
            id = format!("{base}-{n}");
        }
        let mut pane = Pane {
            id: id.clone(),
            name: Some(name),
            ..Default::default()
        };
        match item.kind {
            QuickKind::Terminal => pane.kind = PaneKind::Console,
            QuickKind::Claude | QuickKind::Codex => {
                pane.kind = PaneKind::Agent;
                pane.agent = Some(Agent {
                    kind: if item.kind == QuickKind::Claude {
                        AgentKind::Claude
                    } else {
                        AgentKind::Codex
                    },
                    ..Default::default()
                });
            }
            QuickKind::Command => {
                pane.kind = PaneKind::Server;
                pane.command = Some(item.command.clone());
            }
            QuickKind::Ssh | QuickKind::AskSsh => {
                pane.kind = PaneKind::Console;
                pane.remote = Some(Remote {
                    ssh: Some(host),
                    ..Default::default()
                });
            }
        }
        self.panes.push(pane);
        id
    }
}

impl Config {
    pub fn machine(&self, id: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.id == id)
    }

    /// Copy each saved machine's connection into the panes that are on it.
    pub fn apply_machines(&mut self) {
        let machines = &self.machines;
        for p in self.spaces.iter_mut().flat_map(|s| &mut s.panes) {
            let Some(r) = &mut p.remote else { continue };
            let Some(m) = machines.iter().find(|m| Some(&m.id) == r.machine.as_ref()) else {
                continue;
            };
            r.ssh = Some(m.ssh.clone());
            r.port = m.port;
            r.identity = m.identity.clone();
            r.persist = m.keep || r.attach.is_some();
        }
    }

    /// The pane for a new console on a saved machine (`attach`: on a tmux session already
    /// there), added to a space that holds only that machine's consoles, or to a new one named
    /// after it. A session that has a pane already gets that one. Returns (space, pane).
    pub fn machine_pane(&mut self, id: &str, attach: Option<&str>) -> Option<(String, String)> {
        let m = self.machine(id)?.clone();
        let on_it = |p: &Pane| {
            p.remote
                .as_ref()
                .is_some_and(|r| r.machine.as_deref() == Some(id))
        };
        if attach.is_some() {
            let found = self.spaces.iter().find_map(|s| {
                let p = s.panes.iter().find(|p| {
                    on_it(p)
                        && p.remote
                            .as_ref()
                            .is_some_and(|r| r.attach.as_deref() == attach)
                })?;
                Some((s.id.clone(), p.id.clone()))
            });
            if found.is_some() {
                return found;
            }
        }
        let sid = match self
            .spaces
            .iter()
            .find(|s| !s.panes.is_empty() && s.panes.iter().all(on_it))
        {
            Some(s) => s.id.clone(),
            None => {
                let mut sid = m.id.clone();
                let mut n = 1;
                while self.space(&sid).is_some() {
                    n += 1;
                    sid = format!("{}-{n}", m.id);
                }
                self.spaces.push(Space {
                    id: sid.clone(),
                    name: Some(m.display_name().to_string()),
                    ..Default::default()
                });
                sid
            }
        };
        let space = self.space_mut(&sid)?;
        let name = attach.unwrap_or("terminal").to_string();
        let slug = crate::util::slugify(&name);
        let base = if slug.is_empty() {
            "terminal".to_string()
        } else {
            slug
        };
        let mut pid = base.clone();
        let mut n = 1;
        while space.panes.iter().any(|p| p.id == pid) {
            n += 1;
            pid = format!("{base}-{n}");
        }
        let mut r = m.remote();
        if let Some(a) = attach {
            r.attach = Some(a.to_string());
            r.persist = true;
            r.dir = None;
        }
        space.panes.push(Pane {
            id: pid.clone(),
            name: Some(if n > 1 { format!("{name} {n}") } else { name }),
            kind: PaneKind::Console,
            remote: Some(r),
            ..Default::default()
        });
        Some((sid, pid))
    }

    /// Forget a saved machine. Its panes keep their connection.
    pub fn remove_machine(&mut self, id: &str) {
        self.machines.retain(|m| m.id != id);
        for p in self.spaces.iter_mut().flat_map(|s| &mut s.panes) {
            if let Some(r) = &mut p.remote {
                if r.machine.as_deref() == Some(id) {
                    r.machine = None;
                }
            }
        }
    }

    pub fn space(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }
    /// The pane a target names ("space/pane").
    pub fn pane_at(&self, target: impl AsRef<str>) -> Option<&Pane> {
        let (s, p) = target.as_ref().split_once('/')?;
        self.space(s)?.pane(p)
    }
    /// The space of a target ("space/pane", or just "space").
    pub fn space_of(&self, target: impl AsRef<str>) -> Option<&Space> {
        self.space(target.as_ref().split('/').next()?)
    }
    pub fn space_mut(&mut self, id: &str) -> Option<&mut Space> {
        self.spaces.iter_mut().find(|s| s.id == id)
    }

    /// Delete a pane. Panes that waited for it (`depends_on`, as `pane` or `space/pane`) stop
    /// waiting. Returns false when there was no such pane. `self` still needs saving.
    pub fn remove_pane(&mut self, space: &str, pane: &str) -> bool {
        let full = format!("{space}/{pane}");
        let Some(s) = self.space_mut(space) else {
            return false;
        };
        let before = s.panes.len();
        s.panes.retain(|p| p.id != pane);
        let removed = s.panes.len() != before;
        for sp in &mut self.spaces {
            let own = sp.id == space;
            for p in &mut sp.panes {
                p.startup
                    .depends_on
                    .retain(|d| *d != full && !(own && d == pane));
            }
        }
        removed
    }

    /// Move a pane to another space. If the other space has a pane with that id, the moved one gets
    /// a number after it. Panes of the old space that waited for it (`depends_on`) stop waiting. A
    /// running console is not moved: it keeps running under its old name until it is stopped.
    /// Returns the pane's id in the new space. `self` still needs validating and saving.
    pub fn move_pane(&mut self, from: &str, pane: &str, to: &str) -> Result<String, String> {
        if from == to {
            return Err("that is the space it is in".into());
        }
        if self.space(to).is_none() {
            return Err(format!("no space '{to}'"));
        }
        let src = self
            .space_mut(from)
            .ok_or_else(|| format!("no space '{from}'"))?;
        let at = src
            .panes
            .iter()
            .position(|p| p.id == pane)
            .ok_or_else(|| format!("no pane '{pane}' in {from}"))?;
        let mut moved = src.panes.remove(at);
        // a relative folder was from the old space's folder: say where that was, so it still
        // runs in the same place (an absolute one, or none, needs nothing)
        let old_folder = src
            .folder
            .as_deref()
            .filter(|f| !f.is_empty())
            .map(crate::util::expand);
        if let (Some(cwd), Some(base)) = (moved.cwd.clone(), old_folder) {
            let expanded = crate::util::expand(&cwd);
            if !std::path::Path::new(&expanded).is_absolute() {
                moved.cwd = Some(
                    std::path::Path::new(&base)
                        .join(expanded)
                        .display()
                        .to_string(),
                );
            }
        }
        // what it waited for stays behind
        moved.startup.depends_on.clear();
        let full = format!("{from}/{pane}");
        for sp in &mut self.spaces {
            let own = sp.id == from;
            for p in &mut sp.panes {
                p.startup
                    .depends_on
                    .retain(|d| *d != full && !(own && d == pane));
            }
        }
        let dst = self
            .space_mut(to)
            .ok_or_else(|| format!("no space '{to}'"))?;
        let base = moved.id.clone();
        let mut n = 1;
        while dst.panes.iter().any(|p| p.id == moved.id) {
            n += 1;
            moved.id = format!("{base}-{n}");
        }
        let id = moved.id.clone();
        dst.panes.push(moved);
        Ok(id)
    }
}

#[cfg(test)]
mod quick_tests {
    #[test]
    fn the_theme_follows_the_system_mode() {
        let mut s = super::Settings {
            theme: "midnight".into(),
            ..Default::default()
        };
        // off: always `theme`
        assert_eq!(s.active_theme(Some(true)), "midnight");
        s.theme_auto = true;
        // on, but no light theme chosen yet: `theme`
        assert_eq!(s.active_theme(Some(true)), "midnight");
        s.theme_light = "daylight".into();
        assert_eq!(s.active_theme(Some(true)), "daylight");
        assert_eq!(s.active_theme(Some(false)), "midnight");
        // mode unknown (no window yet): `theme`
        assert_eq!(s.active_theme(None), "midnight");
        // picking a theme in dark mode changes only the dark one
        s.use_theme("ember", Some(false));
        assert_eq!(
            (s.theme_dark.as_str(), s.theme_light.as_str()),
            ("ember", "daylight")
        );
        assert_eq!(s.theme, "midnight");
        // the new fields stay out of files that don't use them
        let plain = toml::to_string(&super::Settings::default()).unwrap();
        assert!(!plain.contains("theme_auto") && !plain.contains("theme_dark"));
    }

    #[test]
    fn targets_name_their_space_and_pane() {
        let mut c = Config::default();
        let mut s = Space {
            id: "web".into(),
            ..Space::default()
        };
        s.add_web_pane("https://a.b");
        c.spaces.push(s);
        assert_eq!(c.pane_at("web/web").map(|p| p.id.as_str()), Some("web"));
        assert!(c.pane_at("web/nope").is_none());
        assert!(c.pane_at("web").is_none());
        assert_eq!(c.space_of("web/web").map(|s| s.id.as_str()), Some("web"));
        assert_eq!(
            c.space_of(String::from("web")).map(|s| s.id.as_str()),
            Some("web")
        );
    }

    #[test]
    fn a_console_kept_in_tmux_gets_no_ctrl_c() {
        let pane = |persist| Pane {
            id: "box".into(),
            kind: PaneKind::Console,
            remote: Some(Remote {
                ssh: Some("dev@box.example".into()),
                persist,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(pane(false).stops_with_ctrl_c());
        assert!(!pane(true).stops_with_ctrl_c());
    }

    #[test]
    fn a_machine_gets_a_space_and_one_pane_per_session() {
        let mut c = Config::default();
        c.machines.push(Machine {
            id: "box".into(),
            ssh: "dev@box.example".into(),
            ..Default::default()
        });
        assert_eq!(c.machine_pane("nope", None), None);
        let pane = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(c.machine_pane("box", None), pane("box", "terminal"));
        assert_eq!(c.machine_pane("box", None), pane("box", "terminal-2"));
        assert_eq!(c.machine_pane("box", Some("work")), pane("box", "work"));
        assert_eq!(c.machine_pane("box", Some("work")), pane("box", "work"));
        assert_eq!(c.spaces.len(), 1);
        assert_eq!(c.spaces[0].panes.len(), 3);
    }

    #[test]
    fn plain_shells() {
        let pane = |cmd: Option<&[&str]>| Pane {
            id: "t".into(),
            command: cmd.map(|c| c.iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        };
        assert!(pane(None).is_plain_shell());
        assert!(pane(Some(&["powershell", "-NoLogo"])).is_plain_shell());
        assert!(pane(Some(&[r"C:\Windows\System32\cmd.exe"])).is_plain_shell());
        assert!(!pane(Some(&["powershell", "-File", "x.ps1"])).is_plain_shell());
        assert!(!pane(Some(&["cmd", "/c", "npm", "run", "dev"])).is_plain_shell());
        assert!(!pane(Some(&["npm", "run", "dev"])).is_plain_shell());
        let mut server = pane(None);
        server.kind = PaneKind::Server;
        assert!(!server.is_plain_shell());
    }

    use super::*;

    fn item(label: &str, kind: QuickKind) -> QuickItem {
        QuickItem {
            label: label.into(),
            kind,
            ..Default::default()
        }
    }

    #[test]
    fn quick_panes_are_valid_and_get_free_ids() {
        let mut cfg = Config::default();
        cfg.spaces.push(Space {
            id: "s".into(),
            ..Default::default()
        });
        let s = cfg.space_mut("s").unwrap();
        assert_eq!(
            s.add_quick_pane(&item("T", QuickKind::Terminal), ""),
            "terminal"
        );
        assert_eq!(
            s.add_quick_pane(&item("T", QuickKind::Terminal), ""),
            "terminal-2"
        );
        assert_eq!(
            s.add_quick_pane(&item("C", QuickKind::Claude), ""),
            "claude"
        );
        assert_eq!(s.add_quick_pane(&item("X", QuickKind::Codex), ""), "codex");
        assert_eq!(
            s.add_quick_pane(&item("SSH…", QuickKind::AskSsh), " dev@my-box.example.com "),
            "ssh-dev-my-box-example-com"
        );
        let ssh = s.panes.last().unwrap();
        assert_eq!(ssh.kind, PaneKind::Console);
        assert_eq!(
            ssh.remote.as_ref().and_then(|r| r.ssh.as_deref()),
            Some("dev@my-box.example.com")
        );
        // a fixed machine, and a program
        let fixed = QuickItem {
            ssh: Some("prod".into()),
            ..item("Prod", QuickKind::Ssh)
        };
        assert_eq!(s.add_quick_pane(&fixed, "ignored"), "ssh-prod");
        let dev = QuickItem {
            command: vec!["npm".into(), "run".into(), "dev".into()],
            ..item("Dev server", QuickKind::Command)
        };
        assert_eq!(s.add_quick_pane(&dev, ""), "dev-server");
        let p = s.panes.last().unwrap();
        assert_eq!(
            p.command.as_deref(),
            Some(&["npm".to_string(), "run".into(), "dev".into()][..])
        );
        assert_eq!(
            s.panes[2].agent.as_ref().map(|a| a.kind),
            Some(AgentKind::Claude)
        );
        // the whole config still validates
        let problems = crate::validate::validate(&cfg);
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn bad_entries_are_reported() {
        let mut cfg = Config::default();
        cfg.settings.quick_add = vec![
            item("", QuickKind::Terminal),
            QuickItem {
                icon: Some("nope".into()),
                ..item("Icon", QuickKind::Terminal)
            },
            item("Cmd", QuickKind::Command),
            item("Ssh", QuickKind::Ssh),
            QuickItem {
                ssh: Some("-oProxyCommand=x".into()),
                ..item("Ssh2", QuickKind::Ssh)
            },
        ];
        let paths: Vec<String> = crate::validate::validate(&cfg)
            .into_iter()
            .map(|p| p.path)
            .collect();
        for want in [
            "settings.quick_add[0].label",
            "settings.quick_add[1].icon",
            "settings.quick_add[2].command",
            "settings.quick_add[3].ssh",
            "settings.quick_add[4].ssh",
        ] {
            assert!(
                paths.iter().any(|p| p == want),
                "{want} missing in {paths:?}"
            );
        }
        cfg.settings.quick_add = vec![QuickItem {
            command: vec!["x".into()],
            ..item("Ok", QuickKind::Command)
        }];
        assert!(crate::validate::validate(&cfg).is_empty());
    }

    #[test]
    fn the_menu_has_the_usual_three_and_then_yours() {
        let mut st = Settings::default();
        let v = quick_items(&st);
        let names: Vec<&str> = v.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(names, ["Claude Code", "Terminal", "SSH…"]);
        assert_eq!(
            v.iter().map(|q| q.icon_name()).collect::<Vec<_>>(),
            ["claude", "shell", "ssh"]
        );
        st.quick_add = vec![
            item("Codex", QuickKind::Codex),
            QuickItem {
                icon: Some("git".into()),
                ..item("Mine", QuickKind::Terminal)
            },
        ];
        let v = quick_items(&st);
        assert_eq!(v.len(), 5);
        assert_eq!((v[3].label.as_str(), v[3].icon_name()), ("Codex", "codex"));
        assert_eq!((v[4].label.as_str(), v[4].icon_name()), ("Mine", "git"));
    }
}

#[cfg(test)]
mod move_tests {
    use super::*;

    fn space(id: &str, panes: &[&str]) -> Space {
        Space {
            id: id.into(),
            panes: panes
                .iter()
                .map(|p| Pane {
                    id: (*p).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn removing_a_pane_frees_what_waited_for_it() {
        let mut cfg = Config::default();
        cfg.spaces.push(space("a", &["db", "web"]));
        cfg.spaces.push(space("b", &["x"]));
        cfg.space_mut("a").unwrap().panes[1]
            .startup
            .depends_on
            .extend(["db".to_string(), "a/db".to_string()]);
        cfg.space_mut("b").unwrap().panes[0]
            .startup
            .depends_on
            .extend(["a/db".to_string(), "x".to_string()]);
        assert!(cfg.remove_pane("a", "db"));
        assert_eq!(cfg.space("a").unwrap().panes.len(), 1);
        assert!(cfg.space("a").unwrap().panes[0]
            .startup
            .depends_on
            .is_empty());
        assert_eq!(cfg.space("b").unwrap().panes[0].startup.depends_on, ["x"]);
        assert!(!cfg.remove_pane("a", "db"), "already gone");
        assert!(!cfg.remove_pane("nope", "x"));
    }

    #[test]
    fn a_pane_moves_to_another_space_and_keeps_a_free_id() {
        let mut cfg = Config::default();
        cfg.spaces.push(space("a", &["web", "db"]));
        cfg.spaces.push(space("b", &["web"]));
        cfg.space_mut("a").unwrap().panes[0]
            .startup
            .depends_on
            .push("db".into());
        cfg.space_mut("a").unwrap().panes[1]
            .startup
            .depends_on
            .push("web".into());
        let id = cfg.move_pane("a", "web", "b").unwrap();
        assert_eq!(id, "web-2");
        assert_eq!(cfg.space("a").unwrap().panes.len(), 1);
        assert!(cfg.space("a").unwrap().panes[0]
            .startup
            .depends_on
            .is_empty());
        let b = cfg.space("b").unwrap();
        assert_eq!(b.panes.len(), 2);
        assert!(b.panes[1].startup.depends_on.is_empty());
        // a relative folder keeps pointing at the same place; other spaces stop waiting for it
        cfg.spaces.push(space("c", &["w"]));
        cfg.space_mut("a").unwrap().folder = Some("C:\\code\\a".into());
        cfg.space_mut("a").unwrap().panes[0].cwd = Some("api".into());
        cfg.space_mut("c").unwrap().panes[0]
            .startup
            .depends_on
            .push("a/db".into());
        cfg.move_pane("a", "db", "b").unwrap();
        let moved = cfg.space("b").unwrap().panes.last().unwrap();
        assert!(
            moved.cwd.as_deref().unwrap().starts_with("C:\\code\\a"),
            "{:?}",
            moved.cwd
        );
        assert!(cfg.space("c").unwrap().panes[0]
            .startup
            .depends_on
            .is_empty());
        assert!(cfg.move_pane("a", "db", "a").is_err());
        assert!(cfg.move_pane("a", "nope", "b").is_err());
        assert!(cfg.move_pane("a", "db", "zzz").is_err());
    }
}

/// "space" or "space/pane".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub space: String,
    pub pane: Option<String>,
}

impl std::str::FromStr for Target {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let mut it = s.splitn(2, '/');
        let space = it.next().unwrap_or_default().trim().to_string();
        let pane = it.next().map(|p| p.trim().to_string());
        if space.is_empty() || pane.as_deref() == Some("") {
            return Err(format!("'{s}' is not <space> or <space>/<pane>"));
        }
        Ok(Target { space, pane })
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.pane {
            Some(p) => write!(f, "{}/{}", self.space, p),
            None => write!(f, "{}", self.space),
        }
    }
}
