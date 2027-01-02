//! `agentdeck mcp`: a Model Context Protocol server on stdio, so AI agents (Claude Code,
//! Codex, Hermes…) can read and change the configuration and run panes.
//! Every write goes through agentdeck-core (validation, atomic save, backup); the window
//! picks changes up live. See docs/AI-INTERFACE.md.

use agentdeck_core::console;
use agentdeck_core::edit::{apply_to_target, parse_op, rename_pane, rename_space, Op};
use agentdeck_core::store::Request;
use agentdeck_core::*;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{schemars, tool, tool_handler, tool_router, ErrorData, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

type Out = Result<CallToolResult, ErrorData>;

fn ok(v: Value) -> Out {
    Ok(CallToolResult::success(vec![ContentBlock::text(
        serde_json::to_string_pretty(&v).unwrap_or_default(),
    )]))
}

/// Run something on a browser's page (blocking DevTools calls, off the async threads).
async fn on_page<T: Send + 'static>(
    home: std::path::PathBuf,
    id: String,
    f: impl FnOnce(&mut cdp::Page) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || {
        let b = cdp::find(&home, &id)?;
        cdp::tab_allowed(&b)?;
        let mut p = cdp::Page::of(&b)?;
        f(&mut p)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

fn page_out<T>(r: Result<T, String>, done: impl FnOnce(T) -> Value) -> Out {
    match r {
        Ok(v) => ok(done(v)),
        Err(e) => fail(e),
    }
}

/// The headless browsers this server (this agent's session) started and hasn't closed: their
/// name and process (a name can be given again to another agent's browser later).
static HEADLESS: std::sync::Mutex<Vec<(String, Option<u32>)>> = std::sync::Mutex::new(Vec::new());

fn fail(msg: impl std::fmt::Display) -> Out {
    Ok(CallToolResult::error(vec![ContentBlock::text(format!(
        "{msg:#}"
    ))]))
}

/// Env values whose names look secret are hidden from the AI.
fn looks_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
    ]
    .iter()
    .any(|w| n.contains(w))
}

fn redact(mut cfg: Config) -> Config {
    for vars in cfg.profiles.values_mut() {
        for (k, v) in vars.iter_mut() {
            if looks_secret(k) {
                *v = "<redacted>".into();
            }
        }
    }
    for s in &mut cfg.spaces {
        for p in &mut s.panes {
            for (k, v) in p.env.iter_mut() {
                if looks_secret(k) {
                    *v = "<redacted>".into();
                }
            }
        }
    }
    cfg
}

// ---------------------------------------------------------------- parameters

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UpsertSpaceArg {
    /// The space. Fields as in the config file; `panes` may be omitted to keep the existing ones.
    pub space: Space,
    /// When updating: id it had before (to rename it). Omit to create or update by `space.id`.
    pub previous_id: Option<String>,
    /// When updating: also replace its panes with `space.panes` (default false keeps them).
    #[serde(default)]
    pub replace_panes: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UpsertPaneArg {
    /// Space id.
    pub space: String,
    /// The pane: `command` (argv list) or `agent` (claude | codex | ollama-claude | custom).
    pub pane: Pane,
    /// When updating: id it had before (to rename it).
    pub previous_id: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DeleteArg {
    /// "space" or "space/pane"
    pub target: String,
    /// Must be true: deleting is destructive (a backup is kept).
    pub confirm: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct MoveArg {
    /// "space" or "space/pane"
    pub target: String,
    /// -1 = up, 1 = down (any amount).
    pub delta: i32,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SetArg {
    /// "space", "space/pane", or "settings".
    pub target: String,
    /// Dotted changes: "startup.restart=on-failure", "color=#FF8800", "tags+=web", "-icon" (remove).
    pub changes: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StartupArg {
    /// "space" or "space/pane".
    pub target: String,
    /// Startup options to change, e.g. {"autostart": true, "depends_on": ["db"], "ready": {"port": 5173}}.
    pub options: serde_json::Map<String, Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ProfileArg {
    pub name: String,
    /// Variables to set; an empty string removes a variable.
    pub vars: BTreeMap<String, String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StartArg {
    /// "space" or "space/pane".
    pub target: String,
    /// Whole space only: start just the panes marked autostart.
    #[serde(default)]
    pub autostart_only: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct StopArg {
    /// "space" or "space/pane".
    pub target: String,
    /// Kill right away instead of Ctrl+C first.
    #[serde(default)]
    pub force: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CliArg {
    /// The command and its arguments, one per item, as on the command line after `agentdeck`:
    /// ["template", "list"], ["forward", "add", "web", "--ssh", "me@vps", "--local", "5173",
    /// "--remote", "5173"], ["task", "merge", "web-login"], ["doctor"], ["update", "--check"].
    pub args: Vec<String>,
    /// Required for commands that remove or replace something (rm, task merge/discard/pr, sync
    /// use/off, update, phone revoke, template/profile/forward rm): ask the person first.
    #[serde(default)]
    pub confirm: bool,
}

/// Commands the `agentdeck` tool refuses: internal ones, interactive ones, and making a phone
/// pairing code (it lets a phone into the consoles: only the person does that, at the PC).
/// The command's words without the global flags (`--json` can come before the command too, and
/// must not hide what it is from the checks below).
fn command_words(args: &[String]) -> Vec<&str> {
    args.iter()
        .map(|s| s.as_str())
        .filter(|s| *s != "--json")
        .collect()
}

fn cli_refused(args: &[String]) -> Option<&'static str> {
    let a = command_words(args);
    match a.as_slice() {
        ["exec-pane", ..] | ["mcp", ..] | ["statusline", ..] => Some("internal"),
        ["console", "attach", ..] => Some("interactive: it takes over a terminal"),
        ["phone", "pair", ..] => {
            Some("pairing a phone is for the person to do at the PC (Settings → Phone, or `agentdeck phone pair` in their own terminal)")
        }
        [] => Some("no command given"),
        _ => None,
    }
}

/// Commands that remove or replace something: they need confirm.
fn cli_needs_confirm(args: &[String]) -> bool {
    let a = command_words(args);
    match a.as_slice() {
        ["rm", ..] => true,
        [_, "rm", ..] => true,
        ["task", "merge" | "discard" | "pr", ..] => true,
        ["sync", "use" | "off", ..] => true,
        ["phone", "revoke", ..] => true,
        // every console, agents included, ends
        ["stop", rest @ ..] => rest.contains(&"--all"),
        // runs an installer downloaded from the agent's maker
        ["agent", "install", ..] => true,
        ["update", rest @ ..] => !rest.contains(&"--check"),
        _ => false,
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct EditorArg {
    /// The file (or folder), a full path.
    pub path: String,
    /// The line to open it at.
    pub line: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SpaceArg {
    /// The space id.
    pub space: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RepoArg {
    /// The space id.
    pub space: String,
    /// Which of its repos: its folder name (as list_repos gives it) or path. Can be left out
    /// when the space has only one.
    pub repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitFilesArg {
    /// The space id.
    pub space: String,
    /// Which of its repos (folder name or path); can be left out when it has only one.
    pub repo: Option<String>,
    /// The files, as git_status gives them.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Every changed file (git_stage only).
    #[serde(default)]
    pub all: bool,
    /// Required by git_discard: the changes can't be brought back. Ask the person first.
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitCommitArg {
    pub space: String,
    pub repo: Option<String>,
    /// The commit message.
    pub message: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitSyncArg {
    pub space: String,
    pub repo: Option<String>,
    /// "fetch", "pull" (fast-forward only) or "push" (sets the upstream the first time).
    pub action: String,
    /// Required for push (it publishes the commits). Ask the person first.
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitBranchArg {
    pub space: String,
    pub repo: Option<String>,
    /// Switch to this existing branch…
    pub switch_to: Option<String>,
    /// …or make this new branch and switch to it.
    pub create: Option<String>,
    /// …or delete this local branch.
    pub delete: Option<String>,
    /// Needed to delete a branch with commits that are nowhere else (they are lost).
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitMergeArg {
    pub space: String,
    pub repo: Option<String>,
    /// The branch to merge into the current one. Conflicts are left to resolve (git_status
    /// lists them; git_resolve settles each file).
    pub branch: Option<String>,
    /// Abort the merge that is stopped instead (needs confirm: the merge's progress is lost).
    #[serde(default)]
    pub abort: bool,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitStashArg {
    pub space: String,
    pub repo: Option<String>,
    /// "push" (put the changes aside, new files too), "apply", "pop" or "drop" (needs confirm).
    pub action: String,
    /// For push: what it is.
    pub message: Option<String>,
    /// For apply, pop and drop: the entry as git_status gives it ("stash@{0}").
    pub entry: Option<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct GitResolveArg {
    pub space: String,
    pub repo: Option<String>,
    /// The file in conflict.
    pub path: String,
    /// Where both sides changed: "ours" (the current branch), "theirs" (the branch merged in) or
    /// "both" (ours first, their changed words merged in when they don't overlap). What only one
    /// side changed is kept either way. For a file one side deleted: "delete", or the side that
    /// kept it. The file is written and staged.
    pub take: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RepoDiffArg {
    /// The space id.
    pub space: String,
    /// Which of its repos (folder name or path); can be left out when it has only one.
    pub repo: Option<String>,
    /// The file, as git_status (or the comparison) gives it. Can be left out with base.
    pub path: Option<String>,
    /// The staged side (what the next commit takes) instead of what isn't staged yet.
    pub staged: Option<bool>,
    /// Compare branches instead: a local branch to compare with, e.g. "main".
    pub base: Option<String>,
    /// The branch compared with base (the one checked out, if left out).
    pub head: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserOpenArg {
    /// The page to open (an address; "localhost:3000" works). Empty: a blank page.
    pub url: Option<String>,
    /// Open it as a tab of this space in the AgentDeck window (the person sees it). Leave out
    /// for a headless browser (no window).
    pub space: Option<String>,
    /// Bring the tab to the front (default: only when the space shows nothing else).
    #[serde(default)]
    pub show: bool,
    /// Keep it as a browser pane of the space (saved in the config, there at the next start).
    /// Only when the person asks for that: otherwise the tab is temporary (gone when closed).
    #[serde(default)]
    pub keep: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ShowImageArg {
    /// The file: a picture (png, jpg, gif, webp, svg), a PDF or an HTML page on this PC.
    pub path: String,
    /// The space whose tab bar shows it (default: the space whose folder holds the file).
    pub space: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserIdArg {
    /// The browser: a tab ("space/pane" or "space/page-1") or a headless one ("headless-1"), from browser_list.
    pub id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserGoArg {
    pub id: String,
    /// The address, or "back" / "forward".
    pub url: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserReadArg {
    pub id: String,
    /// At most this many characters of text (default 20000).
    pub max_chars: Option<usize>,
    /// Also list what can be clicked or filled, each with a selector (default true).
    pub elements: Option<bool>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserClickArg {
    pub id: String,
    /// A CSS selector (e.g. from browser_read's elements: [data-agentdeck="3"]) or the words
    /// the element shows ("Sign in").
    pub target: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserTypeArg {
    pub id: String,
    /// The field: a CSS selector, or its label / placeholder.
    pub target: String,
    pub text: String,
    /// Empty the field first.
    #[serde(default)]
    pub clear: bool,
    /// Press Enter after.
    #[serde(default)]
    pub submit: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserPressArg {
    pub id: String,
    /// "Enter", "Tab", "Escape", "ArrowDown", "PageDown", a letter, or with modifiers
    /// "Control+a", "Shift+Tab".
    pub key: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserScrollArg {
    pub id: String,
    /// Pixels down (negative: up). Default 600.
    pub by: Option<f64>,
    /// Or scroll to this element (selector or words).
    pub to: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserWaitArg {
    pub id: String,
    /// A CSS selector or a text to wait for.
    pub target: String,
    /// Seconds (default 15, max 120).
    pub timeout_s: Option<u64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserShotArg {
    pub id: String,
    /// The whole page, not only what fits on screen.
    #[serde(default)]
    pub full_page: bool,
    /// Also save the PNG here.
    pub file: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserEvalArg {
    pub id: String,
    /// JavaScript run in the page; its value comes back (promises are awaited).
    pub js: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserLogArg {
    pub id: String,
    /// Forget what was read, so the next call shows only new entries.
    #[serde(default)]
    pub clear: bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BrowserCdpArg {
    pub id: String,
    /// A Chrome DevTools Protocol method, e.g. "Network.getCookies", "Emulation.setDeviceMetricsOverride".
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct OutputArg {
    /// "space/pane" (must be open inside the AgentDeck window).
    pub target: String,
    /// How many lines (default 80, max 2000).
    pub lines: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct TaskArg {
    /// The space whose repo to branch from.
    pub space: String,
    /// Task name; the branch becomes task/<name>.
    pub name: String,
    /// Branch to start from (default: the repo's current branch).
    pub from: Option<String>,
    /// "claude" (default), "codex" or "shell".
    pub agent: Option<String>,
    /// First message for the agent, typed once it settles.
    pub prompt: Option<String>,
    /// Also open a shell in it.
    #[serde(default)]
    pub shell: bool,
    /// The account (profile name) its agents log in as; default: the repo's space's.
    pub account: Option<String>,
    /// Which repository, when the space has several: a repo's name or its folder.
    pub repo: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ManualArg {
    /// A section ("tabs", "tasks", "inbox"…) or any word; omit for the list of sections.
    pub topic: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SendArg {
    /// "space/pane" of a console inside AgentDeck.
    pub target: String,
    /// Text to type (several lines go in as one paste).
    #[serde(default)]
    pub text: String,
    /// Press Enter after the text (default true).
    pub enter: Option<bool>,
    /// Keys to press after the text instead of Enter: enter, esc, tab, ctrl+c, up, down, left, right, backspace.
    #[serde(default)]
    pub keys: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct WaitArg {
    /// "space/pane" of a console inside AgentDeck.
    pub target: String,
    /// Seconds without output that count as done (default 5).
    pub quiet_secs: Option<u64>,
    /// Give up after this many seconds (default 600).
    pub timeout_secs: Option<u64>,
    /// Also return its last lines (default 60; 0 for none).
    pub lines: Option<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BackgroundArg {
    /// "space/pane" of an embedded pane in the config (add one with upsert_pane first).
    pub target: String,
    /// Typed into it once it settles, e.g. the first message for an agent.
    pub prompt: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CollectionTarget {
    pub id: String,
    pub enabled: bool,
    /// Must be true to enable: AgentDeck then connects to that machine every few seconds
    /// with the person's existing credentials (ask the person first). Not needed to disable.
    #[serde(default)]
    pub confirm: bool,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct LayoutSource {
    pub name: String,
    /// Package directory, ZIP, JSON, or a GitHub repo (default branch) or tree URL.
    pub source: String,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct ThemeArg {
    pub name: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ThemeTokensArg {
    /// Theme to change (default: the one in use). Built-in themes are read-only.
    pub theme: Option<String>,
    /// "colors.accent=#FF7A1A", "shape.radius_panel=12", "font.ui.family=Segoe UI"…
    pub tokens: Vec<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ValidateArg {
    /// A whole config as TOML text.
    pub toml: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddFoundArg {
    /// Session id (Claude/Codex) or model name (Ollama) from discover_sessions.
    pub id: String,
    /// Space to add it to.
    pub space: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ShowArg {
    /// "space", "space/pane", "space/new", "new", "profiles", "theme", "settings", "setup",
    /// "machines", "discover", "doctor", "board" or "ask".
    pub target: String,
}

// ---------------------------------------------------------------- server

#[derive(Clone)]
pub struct AgentDeckMcp {
    home: Home,
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

impl AgentDeckMcp {
    fn load(&self) -> Result<Config, String> {
        self.home.load().map_err(|e| format!("{e:#}"))
    }

    /// A repo of a space and the space's git identity (commits and pushes act as it).
    fn repo_and_id(
        &self,
        space: &str,
        repo: Option<&str>,
    ) -> Result<
        (
            std::path::PathBuf,
            Option<agentdeck_core::model::GitIdentity>,
        ),
        String,
    > {
        let r = self.pick_repo(space, repo)?;
        let id = self
            .load()?
            .space(space)
            .and_then(|s| s.git_identity.clone());
        Ok((r, id))
    }

    /// A repo of a space, by its folder name or path (or the only one).
    fn pick_repo(&self, space: &str, repo: Option<&str>) -> Result<std::path::PathBuf, String> {
        let cfg = self.load()?;
        let s = cfg.space(space).ok_or(format!("no space {space}"))?;
        let repos = agentdeck_core::repos::find(s);
        let names = || {
            repos
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        match repo.map(str::trim).filter(|r| !r.is_empty()) {
            None if repos.len() == 1 => Ok(repos[0].path.clone()),
            None if repos.is_empty() => Err(format!("{space} has no git repositories")),
            None => Err(format!(
                "{space} has several repos: say which ({})",
                names()
            )),
            Some(r) => repos
                .iter()
                .find(|x| {
                    x.name.eq_ignore_ascii_case(r)
                        || agentdeck_core::repos::same_path(&x.path, std::path::Path::new(r))
                })
                .map(|x| x.path.clone())
                .ok_or(format!("{space} has no repo {r} (it has: {})", names())),
        }
    }

    fn save(&self, cfg: &Config) -> Result<(), String> {
        self.home
            .save(cfg)
            .map_err(|e| format!("not saved — {e:#}"))
    }

    fn status_map(&self) -> BTreeMap<String, live::PaneLive> {
        live::Live::new().map(|mut l| l.scan()).unwrap_or_default()
    }
}

#[tool_router]
impl AgentDeckMcp {
    pub fn new(home: Home) -> Self {
        Self {
            home,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "The whole AgentDeck configuration (spaces, panes, profiles, settings). Values of env vars that look secret are redacted."
    )]
    async fn get_config(&self) -> Out {
        match self.load() {
            Ok(c) => ok(serde_json::to_value(redact(c)).unwrap_or_default()),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "JSON Schema of the configuration file (every field, with descriptions).")]
    async fn get_schema(&self) -> Out {
        ok(serde_json::from_str(&schema::config_schema_json()).unwrap_or_default())
    }

    #[tool(
        description = "Spaces with their panes and what is running right now (running | waiting | stopped)."
    )]
    async fn list_spaces(&self) -> Out {
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let live = self.status_map();
        let v: Vec<Value> = cfg
            .spaces
            .iter()
            .map(|s| {
                json!({
                    "id": s.id, "name": s.display_name(), "folder": s.folder, "color": s.color,
                    "autostart": s.startup.autostart,
                    "panes": s.panes.iter().map(|p| {
                        let t = format!("{}/{}", s.id, p.id);
                        json!({
                            "id": p.id, "name": p.display_name(), "kind": p.kind,
                            "runs": launch::build_argv(&cfg, p).map(|a| a.join(" ")).unwrap_or_default(),
                            "autostart": p.startup.autostart,
                            "open_in": p.open_in.unwrap_or(cfg.settings.open_in),
                            "state": live.get(&t).map(|l| serde_json::to_value(l.state).unwrap_or_default()).unwrap_or(json!("stopped")),
                        })
                    }).collect::<Vec<_>>(),
                })
            })
            .collect();
        ok(json!(v))
    }

    #[tool(
        description = "Create or update a space. To rename, pass previous_id. Existing panes are kept unless replace_panes is true."
    )]
    async fn upsert_space(&self, Parameters(a): Parameters<UpsertSpaceArg>) -> Out {
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let id = a.space.id.clone();
        let existing = a.previous_id.clone().unwrap_or_else(|| id.clone());
        let created = cfg.space(&existing).is_none();
        if created {
            cfg.spaces.push(a.space);
        } else {
            if existing != id {
                if cfg.space(&id).is_some() {
                    return fail(format!("a space '{id}' already exists"));
                }
                rename_space(&mut cfg, &existing, &id);
            }
            let s = cfg.space_mut(&id).expect("exists");
            let panes = std::mem::take(&mut s.panes);
            *s = a.space;
            if !a.replace_panes {
                s.panes = panes;
            }
        }
        match self.save(&cfg) {
            Ok(()) => ok(json!({ "ok": true, "created": created, "space": cfg.space(&id) })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Create or update a pane in a space. To rename, pass previous_id (dependencies are updated)."
    )]
    async fn upsert_pane(&self, Parameters(a): Parameters<UpsertPaneArg>) -> Out {
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        if cfg.space(&a.space).is_none() {
            return fail(format!("no space '{}'", a.space));
        }
        let id = a.pane.id.clone();
        let existing = a.previous_id.clone().unwrap_or_else(|| id.clone());
        let created = cfg
            .space(&a.space)
            .and_then(|s| s.pane(&existing))
            .is_none();
        if !created && existing != id {
            rename_pane(&mut cfg, &a.space, &existing, &id);
        }
        let s = cfg.space_mut(&a.space).expect("exists");
        match s.panes.iter_mut().find(|p| p.id == id) {
            Some(p) if !created => *p = a.pane,
            _ => s.panes.push(a.pane),
        }
        match self.save(&cfg) {
            Ok(()) => ok(
                json!({ "ok": true, "created": created, "pane": cfg.space(&a.space).and_then(|s| s.pane(&id)) }),
            ),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Delete a space or a pane. Requires confirm: true. A backup of the config is kept."
    )]
    async fn delete(&self, Parameters(a): Parameters<DeleteArg>) -> Out {
        if !a.confirm {
            return fail("set confirm: true to delete (ask the person first)");
        }
        let t: Target = match a.target.parse() {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let before = cfg.clone();
        match &t.pane {
            None => cfg.spaces.retain(|s| s.id != t.space),
            Some(p) => {
                if let Some(s) = cfg.space_mut(&t.space) {
                    s.panes.retain(|x| &x.id != p);
                }
            }
        }
        if cfg == before {
            return fail(format!("{t} not found"));
        }
        match self.save(&cfg) {
            Ok(()) => ok(json!({ "ok": true, "deleted": t.to_string() })),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Move a space (in the sidebar) or a pane (in its space) up or down.")]
    async fn move_item(&self, Parameters(a): Parameters<MoveArg>) -> Out {
        let t: Target = match a.target.parse() {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        fn shift<T>(v: &mut Vec<T>, i: usize, d: i32) {
            let j = (i as i64 + d as i64).clamp(0, v.len() as i64 - 1) as usize;
            let x = v.remove(i);
            v.insert(j, x);
        }
        match &t.pane {
            None => match cfg.spaces.iter().position(|s| s.id == t.space) {
                Some(i) => shift(&mut cfg.spaces, i, a.delta),
                None => return fail(format!("no space '{}'", t.space)),
            },
            Some(p) => match cfg
                .space_mut(&t.space)
                .and_then(|s| s.panes.iter().position(|x| &x.id == p).map(|i| (s, i)))
            {
                Some((s, i)) => shift(&mut s.panes, i, a.delta),
                None => return fail(format!("no pane '{t}'")),
            },
        }
        match self.save(&cfg) {
            Ok(()) => ok(json!({ "ok": true })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Change any field by dotted path on a space, a pane or \"settings\": e.g. [\"startup.restart=on-failure\", \"color=#FF8800\", \"tags+=web\", \"-icon\"]. Values are JSON when they parse, else strings."
    )]
    async fn set(&self, Parameters(a): Parameters<SetArg>) -> Out {
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let ops: Result<Vec<Op>, _> = a.changes.iter().map(|c| parse_op(c)).collect();
        let ops = match ops {
            Ok(o) => o,
            Err(e) => return fail(e),
        };
        if let Err(e) = apply_to_target(&mut cfg, &a.target, &ops) {
            return fail(e);
        }
        match self.save(&cfg) {
            Ok(()) => ok(json!({ "ok": true, "updated": a.target })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Change startup options of a space or pane (autostart, delay, depends_on, wait_for, timeout, ready, restart, restart_delay, restart_backoff, max_restarts, restart_window, stop_signal, stop_timeout, pre_start, notify; spaces: autostart, order, delay, when, when_path_exists)."
    )]
    async fn set_startup(&self, Parameters(a): Parameters<StartupArg>) -> Out {
        let changes: Vec<String> = a
            .options
            .iter()
            .map(|(k, v)| format!("startup.{k}={v}"))
            .collect();
        self.set(Parameters(SetArg {
            target: a.target,
            changes,
        }))
        .await
    }

    #[tool(
        description = "Create or update a profile (a named set of env vars panes can use, e.g. CLAUDE_CONFIG_DIR per account). Never put secrets here; use pane env_from = secret:<credential>."
    )]
    async fn set_profile(&self, Parameters(a): Parameters<ProfileArg>) -> Out {
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let p = cfg.profiles.entry(a.name.clone()).or_default();
        for (k, v) in a.vars {
            if v.is_empty() {
                p.remove(&k);
            } else {
                p.insert(k, v);
            }
        }
        match self.save(&cfg) {
            Ok(()) => ok(json!({ "ok": true, "profile": a.name })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Start a space or pane (dependencies first). Panes inside the window are started by the AgentDeck window (opened if needed); others open in Windows Terminal."
    )]
    async fn start(&self, Parameters(a): Parameters<StartArg>) -> Out {
        let t: Target = match a.target.parse() {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        if cfg.space(&t.space).is_none() {
            return fail(format!("no space '{}'", t.space));
        }
        let order = launch::plan_start(&cfg, &t, a.autostart_only, true).unwrap_or_default();
        let embedded = order
            .iter()
            .any(|(s, p)| launch::resolve(&cfg, s, p).is_ok_and(|x| x.open_in == OpenIn::Embedded));
        if embedded {
            let req = Request::Start {
                target: t.to_string(),
                autostart_only: a.autostart_only,
            };
            if live::app_running() {
                return match self.home.push_request(&req) {
                    Ok(()) => {
                        ok(json!({ "ok": true, "message": "the AgentDeck window is starting it" }))
                    }
                    Err(e) => fail(e),
                };
            }
            let app = agentdeck_core::util::current_exe()
                .map(|e| e.with_file_name(agentdeck_core::util::APP_EXE))
                .unwrap_or_default();
            let mut cmd = std::process::Command::new(&app);
            cmd.args(["--start", &t.to_string()]);
            if a.autostart_only {
                cmd.arg("--autostart-only");
            }
            return match cmd.spawn() {
                Ok(_) => {
                    ok(json!({ "ok": true, "message": "opened the AgentDeck window to start it" }))
                }
                Err(e) => fail(format!("could not open {}: {e}", app.display())),
            };
        }
        let exe = agentdeck_core::util::current_exe().unwrap_or_default();
        let running = live::Live::new()
            .map(|mut l| l.running_targets())
            .unwrap_or_default();
        match launch::start(&cfg, &t, a.autostart_only, true, &running, &exe, false) {
            Ok(w) => ok(json!({ "ok": true, "windows_terminal": w })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Stop a space or pane. Inside the window: Ctrl+C first, then forced after stop_timeout (force: true kills now)."
    )]
    async fn stop(&self, Parameters(a): Parameters<StopArg>) -> Out {
        if a.force && live::app_running() {
            // tell the window first, so it doesn't report the end as a crash
            let _ = self.home.push_request(&Request::Stop {
                target: a.target.clone(),
                force: true,
            });
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        if !a.force && live::app_running() {
            return match self.home.push_request(&Request::Stop {
                target: a.target.clone(),
                force: false,
            }) {
                Ok(()) => ok(
                    json!({ "ok": true, "message": "asked the window to stop it (Ctrl+C, then force)" }),
                ),
                Err(e) => fail(e),
            };
        }
        let mut l = match live::Live::new() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let n = if a.target.contains('/') {
            l.stop(&a.target)
        } else {
            l.stop_space(Some(&a.target))
        };
        ok(json!({ "ok": true, "stopped_processes": n }))
    }

    #[tool(
        description = "What is running: per pane running | waiting | stopped, with process ids."
    )]
    async fn status(&self) -> Out {
        ok(serde_json::to_value(self.status_map()).unwrap_or_default())
    }

    #[tool(
        description = "Create a task: a git worktree of a space's repo on its own branch (task/<name>), shown nested under that space, with an agent (claude/codex) or a shell started in it and an optional first prompt. Use it to give a helper agent its own branch so it never edits the same files. Returns the task's space id; its consoles are <id>/claude, <id>/codex or <id>/shell."
    )]
    async fn create_task(&self, Parameters(a): Parameters<TaskArg>) -> Out {
        let home = self.home.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
            use agentdeck_core::task;
            let lock = home.lock()?;
            let mut cfg = home.load()?;
            let starter = match a.agent.as_deref().unwrap_or("claude") {
                "codex" => task::Starter::Codex,
                "shell" => task::Starter::Shell,
                "claude" => task::Starter::Claude,
                other => anyhow::bail!("no agent '{other}' for a task: claude, codex or shell"),
            };
            let id = task::create(
                &mut cfg,
                &task::NewTask {
                    parent: &a.space,
                    name: &a.name,
                    from: a.from.as_deref().unwrap_or(""),
                    starter,
                    shell: a.shell,
                    account: a.account.as_deref(),
                    repo: a.repo.as_deref(),
                },
            )?;
            home.save(&cfg)?;
            drop(lock);
            let s = cfg
                .space(&id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("the task vanished"))?;
            let exe = agentdeck_core::util::current_exe()?;
            for p in &s.panes {
                console::start_pane(&home, &cfg, &format!("{id}/{}", p.id), &exe)?;
            }
            if let (Some(p), Some(first)) = (a.prompt, s.panes.iter().find(|p| p.agent.is_some())) {
                let t = format!("{id}/{}", first.id);
                let w = console::wait(
                    &home.dir,
                    &t,
                    std::time::Duration::from_secs(3),
                    std::time::Duration::from_secs(90),
                )?;
                if let console::Waited::Exited(c) = w {
                    anyhow::bail!("{t} ended ({c}) before it was ready");
                }
                console::send(&home.dir, &t, &p, true)?;
            }
            let t = s.task.clone().unwrap_or_default();
            Ok(
                json!({ "id": id, "branch": t.branch, "base": t.base, "folder": s.folder,
                "consoles": s.panes.iter().map(|p| format!("{id}/{}", p.id)).collect::<Vec<_>>() }),
            )
        })
        .await;
        match r {
            Ok(Ok(v)) => ok(v),
            Ok(Err(e)) => fail(e),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Tasks (git worktrees on their own branches) of every space: id, parent space, branch, base, folder, and lines added/removed so far."
    )]
    async fn list_tasks(&self) -> Out {
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let rows: Vec<Value> = cfg
            .spaces
            .iter()
            .filter_map(|s| {
                let t = s.task.as_ref()?;
                let c = agentdeck_core::task::changes(s).unwrap_or_default();
                Some(
                    json!({ "id": s.id, "parent": t.parent, "branch": t.branch, "base": t.base,
                    "folder": s.folder, "files": c.files, "added": c.added, "removed": c.removed }),
                )
            })
            .collect();
        ok(json!(rows))
    }

    #[tool(
        description = "AgentDeck's user manual: how to do things in the window (tabs, consoles, inbox, tasks, shortcuts, settings). With topic, that section; without, the list of sections. Use it to explain AgentDeck to the person."
    )]
    async fn get_manual(&self, Parameters(a): Parameters<ManualArg>) -> Out {
        let (intro, all) = manual::sections();
        match a.topic.filter(|t| !t.trim().is_empty()) {
            None => ok(json!({
                "intro": intro,
                "sections": all.iter().map(|s| json!({ "topic": s.slug(), "title": s.title })).collect::<Vec<_>>(),
            })),
            Some(q) => match manual::find(&q) {
                Some(s) => ok(json!({ "topic": s.slug(), "title": s.title, "text": s.body })),
                None => fail(format!("nothing in the manual about {q:?}")),
            },
        }
    }

    #[tool(
        description = "Consoles running inside AgentDeck: for each, ms since it last printed (quiet_ms), whether it ended (exit) and whether the window shows it."
    )]
    async fn list_consoles(&self) -> Out {
        ok(serde_json::to_value(console::list(&self.home.dir)).unwrap_or_default())
    }

    #[tool(
        description = "Start a pane inside AgentDeck in the background (no window needed; an open window shows it as a tab). With prompt, waits until it settles and types the prompt + Enter. Use it to hand work to another agent; then wait_for_pane and read_pane_output."
    )]
    async fn start_in_background(&self, Parameters(a): Parameters<BackgroundArg>) -> Out {
        let home = self.home.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let cfg = home.load()?;
            console::start_pane(
                &home,
                &cfg,
                &a.target,
                &agentdeck_core::util::current_exe()?,
            )?;
            if let Some(p) = a.prompt {
                let w = console::wait(
                    &home.dir,
                    &a.target,
                    std::time::Duration::from_secs(3),
                    std::time::Duration::from_secs(90),
                )?;
                if let console::Waited::Exited(c) = w {
                    anyhow::bail!("{} ended ({c}) before it was ready", a.target);
                }
                console::send(&home.dir, &a.target, &p, true)?;
            }
            Ok(())
        })
        .await;
        match r {
            Ok(Ok(())) => ok(json!({ "ok": true })),
            Ok(Err(e)) => fail(e),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Type into a console inside AgentDeck, as if from its keyboard: text, then Enter (or the given keys). Use it to give another agent a task or answer its question."
    )]
    async fn send_to_pane(&self, Parameters(a): Parameters<SendArg>) -> Out {
        let home = self.home.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let mut seq = String::new();
            for k in &a.keys {
                match console::key(k) {
                    Some(s) => seq.push_str(s),
                    None => anyhow::bail!("unknown key {k:?}"),
                }
            }
            let enter = a.enter.unwrap_or(true) && a.keys.is_empty();
            console::send(&home.dir, &a.target, &a.text, enter)?;
            if !seq.is_empty() {
                if !a.text.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
                console::input(&home.dir, &a.target, &seq)?;
            }
            Ok(())
        })
        .await;
        match r {
            Ok(Ok(())) => ok(json!({ "ok": true })),
            Ok(Err(e)) => fail(e),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Wait until a console inside AgentDeck prints nothing for quiet_secs (an agent finished or is waiting for input, a build is done) or ends; returns how it ended (quiet | exited | timed_out) and its last lines."
    )]
    async fn wait_for_pane(&self, Parameters(a): Parameters<WaitArg>) -> Out {
        let home = self.home.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
            let w = console::wait(
                &home.dir,
                &a.target,
                std::time::Duration::from_secs(a.quiet_secs.unwrap_or(5).max(1)),
                std::time::Duration::from_secs(a.timeout_secs.unwrap_or(600)),
            )?;
            let lines = a.lines.unwrap_or(60);
            let text = if lines > 0 {
                Some(console::read(&home.dir, &a.target, lines)?)
            } else {
                None
            };
            Ok(json!({ "target": a.target, "result": w, "output": text }))
        })
        .await;
        match r {
            Ok(Ok(v)) => ok(v),
            Ok(Err(e)) => fail(e),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Run any AgentDeck command (the same as the `agentdeck` CLI, with --json): everything the other tools don't cover, such as templates (template list/save/rm), syncing the config between PCs (sync status/use/off), ssh port forwards (forward add/list/rm), accounts and who is logged in (account list/add/login), profiles (profile list/set/rm), themes (theme new/show), sharing spaces (space export/import), moving a pane (pane move), tasks (task repos/init/merge/pr/discard), the paired phones (phone list/revoke), what a pane would run (resolve), importing old .bat launchers (import), checking the PC (doctor), and updates (update --check), saved ssh machines (machine list/hosts/add/set/rm/test/sessions/open [--attach]), installing coding agents and signing in (agent list/install/login), the MCP servers and skills of a space (tools list/off/on/copy), and saved Git accounts (git-account list/set/rm/use), window actions (split <space> <column>… to show up to four consoles together, e.g. [\"split\",\"web\",\"claude=60\",\"server,tests\"], split <space> --off; restart; popout), and what the agents used (usage). `get_manual` and `agentdeck --help` describe them. Commands that remove or replace something need confirm: true; ask the person first."
    )]
    async fn agentdeck(&self, Parameters(a): Parameters<CliArg>) -> Out {
        if let Some(why) = cli_refused(&a.args) {
            return fail(format!("not from here: {why}"));
        }
        if cli_needs_confirm(&a.args) && !a.confirm {
            return fail(format!(
                "`agentdeck {}` removes or replaces something: set confirm: true (ask the person first)",
                a.args.join(" ")
            ));
        }
        let exe = match agentdeck_core::util::current_exe() {
            Ok(e) => e,
            Err(e) => return fail(e),
        };
        let mut args = a.args.clone();
        if !args.iter().any(|x| x == "--json") {
            args.push("--json".into());
        }
        // started here, so the time limit can end it (waiting alone left it running)
        let mut c = tokio::process::Command::new(exe);
        c.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        c.creation_flags(agentdeck_core::util::CREATE_NO_WINDOW); // no console window
        let child = match c.spawn() {
            Ok(ch) => ch,
            Err(e) => return fail(format!("couldn't run it: {e}")),
        };
        let out = match tokio::time::timeout(
            std::time::Duration::from_secs(300),
            child.wait_with_output(),
        )
        .await
        {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return fail(format!("couldn't run it: {e}")),
            // the future is dropped with the child in it: kill_on_drop ends the program
            Err(_) => return fail("it took more than 5 minutes: stopped it"),
        };
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        // JSON when the command printed it, else its text
        let output = serde_json::from_str::<Value>(&stdout).unwrap_or(Value::String(stdout));
        let v = json!({ "ok": out.status.success(), "output": output, "errors": stderr });
        if out.status.success() {
            ok(v)
        } else {
            Ok(CallToolResult::error(vec![ContentBlock::text(
                serde_json::to_string_pretty(&v).unwrap_or_default(),
            )]))
        }
    }

    #[tool(
        description = "Open a file in the person's code editor (Settings → Editor: VS Code, Cursor, Zed… or their own command), at a line if given."
    )]
    async fn open_in_editor(&self, Parameters(a): Parameters<EditorArg>) -> Out {
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let p = std::path::PathBuf::from(&a.path);
        if !p.exists() {
            return fail(format!("{} doesn't exist", a.path));
        }
        let (folder, file) = if p.is_dir() {
            (Some(p.as_path()), None)
        } else {
            (None, Some(p.as_path()))
        };
        match agentdeck_core::editors::open(&cfg.settings.editor, folder, file, a.line) {
            Ok(said) => ok(json!({ "ok": true, "message": said })),
            Err(e) => fail(format!("{e:#}")),
        }
    }

    #[tool(
        description = "Stage files of a space's repo for the next commit (paths as git_status gives them), or all: true for every change."
    )]
    async fn git_stage(&self, Parameters(a): Parameters<GitFilesArg>) -> Out {
        use agentdeck_core::gitview;
        let (repo, _) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        if a.all {
            return match gitview::stage_all(&repo) {
                Ok(()) => ok(json!({ "ok": true, "staged": "everything" })),
                Err(e) => fail(format!("{e:#}")),
            };
        }
        if a.paths.is_empty() {
            return fail("give paths, or all: true");
        }
        // every path checked before anything is staged: no half-done call
        let st = match gitview::state(&repo) {
            Ok(s) => s,
            Err(e) => return fail(format!("{e:#}")),
        };
        if let Some(p) = a
            .paths
            .iter()
            .find(|p| !st.unstaged.iter().any(|c| &&c.path == p))
        {
            return fail(format!("{p} has no changes to stage (nothing was staged)"));
        }
        let mut done = Vec::new();
        for p in &a.paths {
            if let Err(e) = gitview::stage(&repo, p) {
                return fail(format!("{p}: {e:#} (staged before it: {done:?})"));
            }
            done.push(p.clone());
        }
        ok(json!({ "ok": true, "staged": a.paths }))
    }

    #[tool(
        description = "Take staged files of a space's repo out of the next commit (a rename as a whole)."
    )]
    async fn git_unstage(&self, Parameters(a): Parameters<GitFilesArg>) -> Out {
        use agentdeck_core::gitview;
        let (repo, _) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let st = match gitview::state(&repo) {
            Ok(s) => s,
            Err(e) => return fail(format!("{e:#}")),
        };
        if let Some(p) = a
            .paths
            .iter()
            .find(|p| !st.staged.iter().any(|c| &&c.path == p))
        {
            return fail(format!("{p} isn't staged (nothing was unstaged)"));
        }
        let mut done = Vec::new();
        for p in &a.paths {
            let Some(c) = st.staged.iter().find(|c| &c.path == p) else {
                continue;
            };
            if let Err(e) = gitview::unstage(&repo, c) {
                return fail(format!("{p}: {e:#} (unstaged before it: {done:?})"));
            }
            done.push(p.clone());
        }
        ok(json!({ "ok": true, "unstaged": a.paths }))
    }

    #[tool(
        description = "Throw away the changes to files of a space's repo that aren't staged (a new, untracked file is deleted). They can't be brought back: needs confirm: true, ask the person first."
    )]
    async fn git_discard(&self, Parameters(a): Parameters<GitFilesArg>) -> Out {
        use agentdeck_core::gitview;
        if !a.confirm {
            return fail("set confirm: true to throw changes away (ask the person first)");
        }
        let (repo, _) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let st = match gitview::state(&repo) {
            Ok(s) => s,
            Err(e) => return fail(format!("{e:#}")),
        };
        if let Some(p) = a
            .paths
            .iter()
            .find(|p| !st.unstaged.iter().any(|c| &&c.path == p))
        {
            return fail(format!(
                "{p} has no unstaged changes (nothing was thrown away)"
            ));
        }
        let mut done = Vec::new();
        for p in &a.paths {
            let Some(c) = st.unstaged.iter().find(|c| &c.path == p) else {
                continue;
            };
            if let Err(e) = gitview::discard(&repo, c) {
                return fail(format!("{p}: {e:#} (thrown away before it: {done:?})"));
            }
            done.push(p.clone());
        }
        ok(json!({ "ok": true, "thrown_away": a.paths }))
    }

    #[tool(
        description = "Commit what is staged in a space's repo, as the space's git identity (the name and email its Git view shows)."
    )]
    async fn git_commit(&self, Parameters(a): Parameters<GitCommitArg>) -> Out {
        let (repo, id) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        if a.message.trim().is_empty() {
            return fail("a commit needs a message");
        }
        match agentdeck_core::gitview::commit(&repo, id.as_ref(), &a.message) {
            Ok(t) => ok(json!({ "ok": true, "result": t })),
            Err(e) => fail(format!("{e:#}")),
        }
    }

    #[tool(
        description = "fetch, pull (fast-forward only) or push a space's repo with the space's login. push publishes the commits: needs confirm: true, ask the person first."
    )]
    async fn git_sync(&self, Parameters(a): Parameters<GitSyncArg>) -> Out {
        use agentdeck_core::gitview;
        if !matches!(a.action.as_str(), "fetch" | "pull" | "push") {
            return fail("action is fetch, pull or push");
        }
        if a.action == "push" && !a.confirm {
            return fail(
                "set confirm: true to push (it publishes the commits; ask the person first)",
            );
        }
        let (repo, id) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        // a status that fails isn't "no upstream" (push would then set origin as the upstream)
        let has_up = match gitview::state(&repo) {
            Ok(s) => s.upstream.is_some(),
            Err(e) => return fail(format!("{e:#}")),
        };
        let action = a.action.clone();
        let r =
            tokio::task::spawn_blocking(move || gitview::sync(&repo, id.as_ref(), &action, has_up))
                .await;
        match r {
            Ok(Ok(t)) => ok(json!({ "ok": true, "result": t })),
            Ok(Err(e)) => fail(format!("{e:#}")),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Switch a space's repo to another branch (switch_to), make a new branch and switch to it (create), or delete a local one (delete; one with commits that are nowhere else needs confirm: ask the person first)."
    )]
    async fn git_branch(&self, Parameters(a): Parameters<GitBranchArg>) -> Out {
        use agentdeck_core::gitview;
        let (repo, _) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        if let Some(b) = &a.delete {
            return match gitview::delete_branch(&repo, b, a.confirm) {
                Ok(()) => ok(json!({ "ok": true, "result": format!("deleted {b}") })),
                Err(e) => fail(format!("{e:#}")),
            };
        }
        let r = match (&a.switch_to, &a.create) {
            (_, Some(b)) => {
                gitview::create_branch(&repo, b).map(|_| format!("on the new branch {b}"))
            }
            (Some(b), None) => gitview::switch(&repo, b).map(|_| format!("on {b}")),
            (None, None) => return fail("give switch_to, create or delete"),
        };
        match r {
            Ok(t) => ok(json!({ "ok": true, "result": t })),
            Err(e) => fail(format!("{e:#}")),
        }
    }

    #[tool(
        description = "Merge a branch into the current one of a space's repo, as the space's identity; conflicts are left to resolve (git_status lists them, git_resolve settles each file, then git_commit). abort: true (with confirm) gives up a stopped merge."
    )]
    async fn git_merge(&self, Parameters(a): Parameters<GitMergeArg>) -> Out {
        use agentdeck_core::gitview;
        let (repo, id) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        if a.abort {
            if !a.confirm {
                return fail("set confirm: true to abort the merge (its progress is lost; ask the person first)");
            }
            return match gitview::merge_abort(&repo) {
                Ok(()) => ok(json!({ "ok": true, "result": "merge aborted" })),
                Err(e) => fail(format!("{e:#}")),
            };
        }
        let Some(b) = a.branch.as_deref() else {
            return fail("give the branch to merge (or abort: true)");
        };
        match gitview::merge(&repo, id.as_ref(), b) {
            Ok(t) => ok(json!({ "ok": true, "result": t, "merging": gitview::merging(&repo) })),
            Err(e) => fail(format!("{e:#}")),
        }
    }

    #[tool(
        description = "Stash in a space's repo: push (put the changes aside, new files too, with an optional message), or apply / pop / drop an entry (\"stash@{0}\", as git_status lists them; drop needs confirm)."
    )]
    async fn git_stash(&self, Parameters(a): Parameters<GitStashArg>) -> Out {
        use agentdeck_core::gitview;
        let (repo, id) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let r = match a.action.as_str() {
            "push" => gitview::stash_push(&repo, id.as_ref(), a.message.as_deref().unwrap_or("")),
            "apply" | "pop" | "drop" => {
                if a.action == "drop" && !a.confirm {
                    return fail("set confirm: true to drop it (it can't be brought back; ask the person first)");
                }
                let Some(e) = a.entry.as_deref() else {
                    return fail("give the entry (stash@{n}, from git_status)");
                };
                // by its commit: the name moves when another stash comes or goes
                let Some(s) = gitview::stashes(&repo)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|s| s.entry == e)
                else {
                    return fail(format!("no stash {e}"));
                };
                gitview::stash_do(&repo, &a.action, &s.hash).map(|e| format!("{} {e}", a.action))
            }
            _ => return fail("action is push, apply, pop or drop"),
        };
        match r {
            Ok(t) => ok(json!({ "ok": true, "result": t })),
            Err(e) => fail(format!("{e:#}")),
        }
    }

    #[tool(
        description = "Settle a file in conflict in a space's repo, as the Git view's three-way merge does: where both sides changed, take ours, theirs or both; what only one side changed is kept. For a file one side deleted, delete or keep it. The file is written and staged; commit when no conflict is left."
    )]
    async fn git_resolve(&self, Parameters(a): Parameters<GitResolveArg>) -> Out {
        use agentdeck_core::gitview;
        use agentdeck_core::merge3::{Input, Merge, State};
        let (repo, _) = match self.repo_and_id(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        // only a file git lists as in conflict (not a settled one, a typo, or a path outside)
        match gitview::state(&repo) {
            Ok(st)
                if st
                    .unstaged
                    .iter()
                    .any(|c| c.kind == "conflict" && c.path == a.path) => {}
            Ok(_) => {
                return fail(format!(
                    "{} isn't in conflict (git_status lists the files that are)",
                    a.path
                ))
            }
            Err(e) => return fail(format!("{e:#}")),
        }
        let m = match Merge::of_conflict(&repo, &a.path) {
            Ok(m) => m,
            Err(e) => return fail(format!("{e:#}")),
        };
        if let Some(gone) = m.deleted {
            let gone_name = if gone == Input::Ours {
                "ours"
            } else {
                "theirs"
            };
            let r = match a.take.as_str() {
                "delete" => {
                    gitview::resolve_by_deleting(&repo, &a.path).map(|_| "deleted".to_string())
                }
                t if t == gone_name => {
                    gitview::resolve_by_deleting(&repo, &a.path).map(|_| "deleted".to_string())
                }
                "ours" | "theirs" | "both" => {
                    gitview::save_resolved(&repo, &a.path, &m.lines(gone.other()).join("\n"))
                        .map(|_| "kept with the other side's changes, staged".to_string())
                }
                _ => return fail("take is ours, theirs, both or delete"),
            };
            return match r {
                Ok(t) => ok(json!({ "ok": true, "result": t })),
                Err(e) => fail(format!("{e:#}")),
            };
        }
        let pick = match a.take.as_str() {
            "ours" => State::Ours,
            "theirs" => State::Theirs,
            "both" => State::Both {
                first: Input::Ours,
                smart: true,
            },
            _ => return fail("take is ours, theirs or both"),
        };
        let states: Vec<State> = m
            .ranges
            .iter()
            .zip(m.initial_states())
            .map(|(r, s)| if r.is_conflicting() { pick } else { s })
            .collect();
        let text = m.result(&states).join("\n");
        match gitview::save_resolved(&repo, &a.path, &text) {
            Ok(done) => ok(
                json!({ "ok": true, "staged": done, "conflicts_taken": a.take,
                "conflicting_places": m.ranges.iter().filter(|r| r.is_conflicting()).count() }),
            ),
            Err(e) => fail(format!("{e:#}")),
        }
    }

    #[tool(
        description = "The git repositories a space works in (its folder, the repos in it, and its panes' folders: the ones its Git view shows), each with its branch, what it tracks, ahead/behind, and how many files are staged, changed or in conflict, and whether a merge is stopped."
    )]
    async fn list_repos(&self, Parameters(a): Parameters<SpaceArg>) -> Out {
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let Some(space) = cfg.space(&a.space) else {
            return fail(format!("no space {}", a.space));
        };
        let v: Vec<Value> = agentdeck_core::repos::find(space)
            .into_iter()
            .map(|r| match agentdeck_core::gitview::state(&r.path) {
                Ok(st) => json!({
                    "name": r.name, "path": r.path,
                    "branch": st.branch, "upstream": st.upstream,
                    "ahead": st.ahead, "behind": st.behind,
                    "staged": st.staged.len(),
                    "changed": st.unstaged.iter().filter(|c| c.kind != "conflict").count(),
                    "conflicts": st.unstaged.iter().filter(|c| c.kind == "conflict").count(),
                    "merging": agentdeck_core::gitview::merging(&r.path),
                }),
                Err(e) => json!({ "name": r.name, "path": r.path, "error": format!("{e:#}") }),
            })
            .collect();
        ok(json!(v))
    }

    #[tool(
        description = "One repo of a space in detail: its branch, upstream, ahead/behind, each file staged and not (with its kind: modified, new, deleted, renamed, conflict, untracked), the stash entries, and whether a merge is stopped."
    )]
    async fn git_status(&self, Parameters(a): Parameters<RepoArg>) -> Out {
        let repo = match self.pick_repo(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let st = match agentdeck_core::gitview::state(&repo) {
            Ok(s) => s,
            Err(e) => return fail(format!("{e:#}")),
        };
        let files = |v: &[agentdeck_core::gitview::Change]| {
            v.iter()
                .map(|c| json!({ "path": c.path, "kind": c.kind, "from": c.from }))
                .collect::<Vec<_>>()
        };
        let stashes: Vec<Value> = agentdeck_core::gitview::stashes(&repo)
            .unwrap_or_default()
            .into_iter()
            .map(|s| json!({ "entry": s.entry, "message": s.subject }))
            .collect();
        ok(json!({
            "path": repo, "branch": st.branch, "upstream": st.upstream,
            "ahead": st.ahead, "behind": st.behind,
            "staged": files(&st.staged), "not_staged": files(&st.unstaged),
            "stashes": stashes, "merging": agentdeck_core::gitview::merging(&repo),
        }))
    }

    #[tool(
        description = "The diff of one file of a space's repo, as text (+ added, - removed, with @@ hunks): what isn't staged yet, or with staged: true what is. A new (untracked) file shows whole. With base (a branch, e.g. main) it compares branches instead: without path, the commits ahead and behind and the files head changed; with path, that file's diff."
    )]
    async fn git_diff(&self, Parameters(a): Parameters<RepoDiffArg>) -> Out {
        use agentdeck_core::gitview::{self, Line};
        let repo = match self.pick_repo(&a.space, a.repo.as_deref()) {
            Ok(r) => r,
            Err(e) => return fail(e),
        };
        let staged = a.staged.unwrap_or(false);
        let st = match gitview::state(&repo) {
            Ok(s) => s,
            Err(e) => return fail(format!("{e:#}")),
        };
        let lines = if let Some(base) = a.base.as_deref() {
            let head = a.head.as_deref().unwrap_or(&st.branch);
            let found = match gitview::compare(&repo, base, head) {
                Ok(f) => f,
                Err(e) => return fail(format!("{e:#}")),
            };
            let Some(path) = a.path.as_deref() else {
                let files: Vec<Value> = found
                    .files
                    .iter()
                    .map(|(c, n)| {
                        json!({
                            "path": c.path, "kind": c.kind, "from": c.from,
                            "added": n.map(|n| n.0), "removed": n.map(|n| n.1),
                        })
                    })
                    .collect();
                return ok(json!({
                    "base": base, "head": head, "ahead": found.ahead,
                    "behind": found.behind, "files": files,
                }));
            };
            let Some((c, _)) = found.files.iter().find(|(c, _)| c.path == path) else {
                return fail(format!("{head} doesn't change {path} compared with {base}"));
            };
            gitview::compare_diff(&repo, base, head, c)
        } else {
            let Some(path) = a.path.as_deref() else {
                return fail("give path (a file git_status lists), or base to compare branches");
            };
            let list = if staged { &st.staged } else { &st.unstaged };
            let Some(c) = list.iter().find(|c| c.path == path) else {
                return fail(format!(
                    "{path} has no {} changes (git_status lists the files)",
                    if staged { "staged" } else { "unstaged" }
                ));
            };
            gitview::diff(&repo, c, staged)
        };
        let lines = match lines {
            Ok(l) => l,
            Err(e) => return fail(format!("{e:#}")),
        };
        let mut text = String::new();
        for l in &lines {
            match l {
                Line::Hunk(h) => text.push_str(h),
                Line::Same { text: t, .. } => {
                    text.push(' ');
                    text.push_str(t);
                }
                Line::Added { text: t, .. } => {
                    text.push('+');
                    text.push_str(t);
                }
                Line::Removed { text: t, .. } => {
                    text.push('-');
                    text.push_str(t);
                }
                Line::Note(n) => {
                    text.push_str("\\ ");
                    text.push_str(n);
                }
            }
            text.push('\n');
        }
        let (added, removed) = gitview::counts(&lines);
        ok(
            json!({ "path": a.path, "staged": staged, "added": added, "removed": removed, "diff": text }),
        )
    }

    #[tool(
        description = "The last lines a pane printed. Works for consoles inside AgentDeck (also with the window closed) and for panes open inside the window."
    )]
    async fn read_pane_output(&self, Parameters(a): Parameters<OutputArg>) -> Out {
        let lines = a.lines.unwrap_or(80).clamp(1, 2000);
        // consoles in the background host can be read with or without the window
        if console::list(&self.home.dir)
            .iter()
            .any(|c| c.target == a.target)
        {
            return match console::read(&self.home.dir, &a.target, lines as u32) {
                Ok(text) => ok(json!({ "target": a.target, "output": text.trim_end() })),
                Err(e) => fail(e),
            };
        }
        // not running: what it showed when it ended (kept), or how it ended
        let ended = |home: &agentdeck_core::Home, target: &str| match console::read(
            &home.dir,
            target,
            lines as u32,
        ) {
            Ok(text) => {
                ok(json!({ "target": target, "output": text.trim_end(), "running": false }))
            }
            Err(e) => fail(e),
        };
        if !live::app_running() {
            return ended(&self.home, &a.target);
        }
        let file = self.home.output_snapshot(&a.target);
        let _ = std::fs::remove_file(&file);
        if let Err(e) = self.home.push_request(&Request::Snapshot {
            target: a.target.clone(),
            lines,
        }) {
            return fail(e);
        }
        for _ in 0..40 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            if let Ok(text) = std::fs::read_to_string(&file) {
                let _ = std::fs::remove_file(&file);
                return ok(json!({ "target": a.target, "output": text.trim_end() }));
            }
        }
        ended(&self.home, &a.target)
    }

    #[tool(
        description = "Open an editor in the AgentDeck window so the person can review or fill it in: \"space\", \"space/pane\", \"space/new\", \"new\", \"profiles\" or \"theme\"."
    )]
    async fn show_editor(&self, Parameters(a): Parameters<ShowArg>) -> Out {
        if live::app_running() {
            return match self.home.push_request(&Request::Show { target: a.target }) {
                Ok(()) => ok(json!({ "ok": true })),
                Err(e) => fail(e),
            };
        }
        let app = agentdeck_core::util::current_exe()
            .map(|e| e.with_file_name(agentdeck_core::util::APP_EXE))
            .unwrap_or_default();
        match std::process::Command::new(&app)
            .args(["--edit", &a.target])
            .spawn()
        {
            Ok(_) => ok(json!({ "ok": true, "message": "opened the AgentDeck window" })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Browsers agents can use: tabs in the AgentDeck window (the person sees them) and headless ones. Each with its DevTools port on 127.0.0.1."
    )]
    async fn browser_list(&self) -> Out {
        // an agent AgentDeck started sees its own space's tabs (and the headless browsers)
        let all = cdp::browsers(&self.home.dir);
        let (mine, other): (Vec<_>, Vec<_>) =
            all.into_iter().partition(|b| cdp::tab_allowed(b).is_ok());
        let mut v = json!({ "browsers": mine });
        if !other.is_empty() {
            v["other_spaces_tabs"] = json!(other.len());
        }
        ok(v)
    }

    #[tool(
        description = "Open a browser: with `space`, a tab in that space of the AgentDeck window (to show the person, or test their web app); without, a headless browser (no window). The tab is temporary (not saved, gone when closed): set `keep` only when the person asks to keep it as a browser pane of the space. An agent AgentDeck started opens tabs in its own space only. Gives its id for the other browser_ tools."
    )]
    async fn browser_open(&self, Parameters(a): Parameters<BrowserOpenArg>) -> Out {
        let home = self.home.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<cdp::Browser> {
            match a.space {
                None => {
                    let b = cdp::open_headless(&home.dir, a.url.as_deref())?;
                    // stopped when this agent's session ends (see run)
                    if let Ok(mut l) = HEADLESS.lock() {
                        l.push((b.id.clone(), b.pid));
                    }
                    Ok(b)
                }
                Some(space) => {
                    if !live::app_running() {
                        anyhow::bail!("tabs open in the AgentDeck window, which isn't open: leave out `space` for a headless browser");
                    }
                    let cfg = home.load()?;
                    if cfg.space(&space).is_none() {
                        anyhow::bail!("no space '{space}'");
                    }
                    if let Some(own) = cdp::own_space().filter(|o| *o != space) {
                        anyhow::bail!(
                            "this agent works in the space '{own}': open tabs there (another space's tabs are the person's or another agent's)"
                        );
                    }
                    // a temporary tab unless asked to keep it (a viewer tab: not saved as a pane,
                    // not reopened, gone when closed)
                    let id = if a.keep {
                        cdp::free_tab_id(&home.dir, &space)
                    } else {
                        cdp::free_tab_id_as(&home.dir, &space, "view")
                    };
                    home.push_request(&Request::BrowserOpen {
                        space,
                        url: a.url.unwrap_or_default(),
                        id: Some(id.clone()),
                        show: a.show,
                    })?;
                    cdp::wait_for_tab(&home.dir, &id, 20)
                }
            }
        })
        .await;
        match r {
            Ok(Ok(b)) => ok(json!({ "ok": true, "browser": b })),
            Ok(Err(e)) => fail(format!("{e:#}")),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Show the person a file in the AgentDeck window: a picture (a screenshot, a chart), an SVG, a PDF or an HTML page, opened as a browser tab of a space and brought to the front. Gives the tab's id (browser_close closes it; it isn't kept as a pane or reopened at the next start)."
    )]
    async fn show_image(&self, Parameters(a): Parameters<ShowImageArg>) -> Out {
        let home = self.home.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<cdp::Browser> {
            if !live::app_running() {
                anyhow::bail!("the AgentDeck window isn't open");
            }
            let path = std::path::PathBuf::from(&a.path);
            let url = cdp::file_url(&a.path)
                .ok_or_else(|| anyhow::anyhow!("no file at {} (give its full path)", a.path))?;
            let cfg = home.load()?;
            let space = match a.space {
                Some(s) if cfg.space(&s).is_some() => s,
                Some(s) => anyhow::bail!("no space '{s}'"),
                // the space whose folder holds it (the deepest one)
                None => cfg
                    .spaces
                    .iter()
                    .filter_map(|s| {
                        let f = s.folder.as_deref()?;
                        let f = std::path::PathBuf::from(agentdeck_core::util::expand(f));
                        path.starts_with(&f)
                            .then(|| (f.components().count(), s.id.clone()))
                    })
                    .max()
                    .map(|(_, id)| id)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "no space's folder holds {}: say which space (`space`)",
                            a.path
                        )
                    })?,
            };
            // a viewer tab: not saved as a pane, gone when closed
            let id = cdp::free_tab_id_as(&home.dir, &space, "view");
            home.push_request(&Request::BrowserOpen {
                space,
                url,
                id: Some(id.clone()),
                show: true,
            })?;
            cdp::wait_for_tab(&home.dir, &id, 20)
        })
        .await;
        match r {
            Ok(Ok(b)) => ok(json!({ "ok": true, "shown_as": b.id })),
            Ok(Err(e)) => fail(format!("{e:#}")),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Go to an address in a browser (or \"back\" / \"forward\"); waits for the page to load."
    )]
    async fn browser_go(&self, Parameters(a): Parameters<BrowserGoArg>) -> Out {
        let url = a.url.clone();
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            match url.as_str() {
                "back" => p.history(true)?,
                "forward" => p.history(false)?,
                u => p.navigate(&cdp::address_of(u))?,
            }
            p.eval("location.href")
        })
        .await;
        page_out(r, |u| json!({ "ok": true, "url": u }))
    }

    #[tool(
        description = "Read the page: title, address, visible text, and what can be clicked or filled (each with a selector for browser_click / browser_type)."
    )]
    async fn browser_read(&self, Parameters(a): Parameters<BrowserReadArg>) -> Out {
        let max = a.max_chars.unwrap_or(20_000).max(200);
        let with_el = a.elements.unwrap_or(true);
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            let text = p.text()?;
            let el = if with_el { p.elements()? } else { Value::Null };
            Ok((text, el))
        })
        .await;
        page_out(r, |(text, el)| {
            let cut = text.chars().count() > max;
            let text: String = text.chars().take(max).collect();
            let mut v = json!({ "text": text, "truncated": cut });
            if !el.is_null() {
                v["elements"] = el;
            }
            v
        })
    }

    #[tool(
        description = "Click an element like a person (real mouse events): a CSS selector or the words it shows. Waits for a page it opens."
    )]
    async fn browser_click(&self, Parameters(a): Parameters<BrowserClickArg>) -> Out {
        let t = a.target.clone();
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            let name = p.click(&t)?;
            Ok((name, p.eval("location.href")?))
        })
        .await;
        page_out(
            r,
            |(name, url)| json!({ "ok": true, "clicked": name, "url": url }),
        )
    }

    #[tool(
        description = "Type into a field like a person (a CSS selector, or its label / placeholder); `clear` empties it first, `submit` presses Enter."
    )]
    async fn browser_type(&self, Parameters(a): Parameters<BrowserTypeArg>) -> Out {
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            p.type_into(&a.target, &a.text, a.clear, a.submit)
        })
        .await;
        page_out(r, |name| json!({ "ok": true, "typed_into": name }))
    }

    #[tool(
        description = "Press a key in the page: Enter, Tab, Escape, ArrowDown, PageDown, a letter, Control+a…"
    )]
    async fn browser_press(&self, Parameters(a): Parameters<BrowserPressArg>) -> Out {
        let r = on_page(self.home.dir.clone(), a.id, move |p| p.press(&a.key)).await;
        page_out(r, |_| json!({ "ok": true }))
    }

    #[tool(description = "Scroll the page by pixels, or to an element.")]
    async fn browser_scroll(&self, Parameters(a): Parameters<BrowserScrollArg>) -> Out {
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            p.scroll(a.by, a.to.as_deref())
        })
        .await;
        page_out(r, |_| json!({ "ok": true }))
    }

    #[tool(description = "Wait until an element (CSS selector) or a text is on the page.")]
    async fn browser_wait(&self, Parameters(a): Parameters<BrowserWaitArg>) -> Out {
        let secs = a.timeout_s.unwrap_or(15).min(120);
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            p.wait_for(&a.target, secs)
        })
        .await;
        page_out(r, |_| json!({ "ok": true }))
    }

    #[tool(
        description = "A screenshot of the page (PNG), returned as an image; `full_page` for all of it."
    )]
    async fn browser_screenshot(&self, Parameters(a): Parameters<BrowserShotArg>) -> Out {
        let full = a.full_page;
        let r = on_page(self.home.dir.clone(), a.id, move |p| p.screenshot_png(full)).await;
        let png = match r {
            Ok(png) => png,
            Err(e) => return fail(e),
        };
        if let Some(f) = &a.file {
            if let Err(e) = std::fs::write(f, &png) {
                return fail(format!("couldn't save {f}: {e}"));
            }
        }
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        Ok(CallToolResult::success(vec![
            ContentBlock::image(b64, "image/png"),
            ContentBlock::text(match &a.file {
                Some(f) => format!("saved to {f}"),
                None => "screenshot".to_string(),
            }),
        ]))
    }

    #[tool(description = "Run JavaScript in the page; its value comes back (promises awaited).")]
    async fn browser_eval(&self, Parameters(a): Parameters<BrowserEvalArg>) -> Out {
        let r = on_page(self.home.dir.clone(), a.id, move |p| p.eval(&a.js)).await;
        page_out(r, |v| json!({ "value": v }))
    }

    #[tool(
        description = "The page's console messages and errors (uncaught errors, failed loads, rejected promises), newest last."
    )]
    async fn browser_console(&self, Parameters(a): Parameters<BrowserLogArg>) -> Out {
        let r = on_page(self.home.dir.clone(), a.id, move |p| p.log(a.clear)).await;
        page_out(r, |v| json!({ "messages": v }))
    }

    #[tool(
        description = "The page's network: what it loaded (status, time, size) and its fetch/XHR calls, failures included."
    )]
    async fn browser_network(&self, Parameters(a): Parameters<BrowserLogArg>) -> Out {
        let r = on_page(self.home.dir.clone(), a.id, move |p| p.network(a.clear)).await;
        page_out(r, |v| v)
    }

    #[tool(
        description = "Send any Chrome DevTools Protocol command to the page (full DevTools: cookies, emulation, performance, DOM, CSS…) and get its result."
    )]
    async fn browser_cdp(&self, Parameters(a): Parameters<BrowserCdpArg>) -> Out {
        let params = a.params.unwrap_or_else(|| json!({}));
        let r = on_page(self.home.dir.clone(), a.id, move |p| {
            p.call(&a.method, params)
        })
        .await;
        page_out(r, |v| v)
    }

    #[tool(
        description = "Where a browser's DevTools listen, for other tools: Playwright (chromium.connectOverCDP), Puppeteer (browserURL) or Chrome DevTools MCP (--browserUrl)."
    )]
    async fn browser_devtools(&self, Parameters(a): Parameters<BrowserIdArg>) -> Out {
        let b = match cdp::find(&self.home.dir, &a.id).and_then(|b| cdp::tab_allowed(&b).map(|_| b))
        {
            Ok(b) => b,
            Err(e) => return fail(e),
        };
        let pages =
            tokio::task::spawn_blocking(move || cdp::targets(b.port).map(|t| (b.port, t))).await;
        match pages {
            Ok(Ok((port, t))) => ok(json!({
                "devtools": format!("http://127.0.0.1:{port}"),
                "pages": t,
                "note": "tabs in the window share this browser; each page's window.__agentdeckTab says which tab it is",
            })),
            Ok(Err(e)) => fail(e),
            Err(e) => fail(e),
        }
    }

    #[tool(description = "Close a tab of the window, or stop a headless browser.")]
    async fn browser_close(&self, Parameters(a): Parameters<BrowserIdArg>) -> Out {
        let b = match cdp::find(&self.home.dir, &a.id).and_then(|b| cdp::tab_allowed(&b).map(|_| b))
        {
            Ok(b) => b,
            Err(e) => return fail(e),
        };
        let r = if b.kind == cdp::BrowserKind::Tab {
            self.home
                .push_request(&Request::BrowserClose { id: a.id.clone() })
        } else {
            if let Ok(mut l) = HEADLESS.lock() {
                l.retain(|(id, _)| id != &a.id);
            }
            cdp::close_headless(&self.home.dir, &a.id)
        };
        match r {
            Ok(()) => ok(json!({ "ok": true })),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "List opaque machine IDs and the running app's latest CPU percent, byte counters, Unix timestamp, stale and failed states."
    )]
    async fn machine_telemetry(&self) -> Out {
        match self.load() {
            Ok(cfg) => ok(telemetry::report(&self.home.dir, &cfg)),
            Err(e) => fail(e),
        }
    }
    #[tool(
        description = "Enable or disable fixed read-only periodic sampling on one configured remote target by ID. Enabling requires confirm: true (ask the person first: it connects to the target every few seconds)."
    )]
    async fn set_machine_telemetry(&self, Parameters(a): Parameters<CollectionTarget>) -> Out {
        if a.enabled && !a.confirm {
            return fail("set confirm: true to enable (ask the person first: AgentDeck will connect to that machine every few seconds)");
        }
        let cfg = match self.load() {
            Ok(v) => v,
            Err(e) => return fail(e),
        };
        match telemetry::configure(&self.home.dir, &cfg, &a.id, a.enabled) {
            Ok(()) => ok(telemetry::report(&self.home.dir, &cfg)),
            Err(e) => fail(e),
        }
    }
    #[tool(
        description = "Ask the running app to refresh local and already enabled remote telemetry."
    )]
    async fn refresh_machine_telemetry(&self) -> Out {
        let dir = self.home.dir.join("telemetry");
        match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("refresh"), b"1"))
        {
            Ok(()) => ok(json!({"queued":true})),
            Err(e) => fail(e),
        }
    }
    #[tool(
        description = "Inspect installed layouts and the active layout. Default restores the original UI."
    )]
    async fn list_layouts(&self) -> Out {
        let h = self.home.shared_dir();
        ok(json!({"active":layouts::active(h),"installed":layouts::list(h)}))
    }
    #[tool(
        description = "Import a layout without activating it. Name must match layouts/name.json for folders and archives. Returns component compatibility."
    )]
    async fn install_layout(&self, Parameters(a): Parameters<LayoutSource>) -> Out {
        let h = self.home.shared_dir().to_owned();
        match tokio::task::spawn_blocking(move || layouts::install(&h, &a.name, &a.source)).await {
            Ok(Ok(v)) => ok(v),
            Ok(Err(e)) => fail(e),
            Err(e) => fail(e),
        }
    }
    #[tool(
        description = "Activate a trusted layout and its embedded JavaScript, or use default to reset."
    )]
    async fn use_layout(&self, Parameters(a): Parameters<ThemeArg>) -> Out {
        match layouts::select(self.home.shared_dir(), &a.name) {
            Ok(()) => ok(json!({"active":a.name})),
            Err(e) => fail(e),
        }
    }
    #[tool(description = "Themes available (built-in and files) and which one is in use.")]
    async fn list_themes(&self) -> Out {
        let current = self.load().map(|c| c.settings.theme).unwrap_or_default();
        let v: Vec<Value> = theme::list(self.home.shared_dir())
            .into_iter()
            .map(|(n, b)| json!({ "name": n, "builtin": b, "active": n == current || (current == "default" && n == "midnight") }))
            .collect();
        ok(json!(v))
    }

    #[tool(description = "Switch the window to a theme.")]
    async fn use_theme(&self, Parameters(a): Parameters<ThemeArg>) -> Out {
        if let Err(e) = theme::load(self.home.shared_dir(), &a.name) {
            return fail(e);
        }
        let out = self
            .set(Parameters(SetArg {
                target: "settings".into(),
                changes: vec![format!("theme={}", a.name)],
            }))
            .await;
        let following = self.load().is_ok_and(|c| c.settings.theme_auto);
        if following && out.as_ref().is_ok_and(|r| r.is_error != Some(true)) {
            return ok(json!({
                "ok": true,
                "updated": "settings",
                "note": "saved, but the window is following Windows light or dark: it shows once settings theme_auto is false",
            }));
        }
        out
    }

    #[tool(
        description = "Read all resolved theme tokens for the active saved theme, including layout, sidebar art, cards, tabs, status bar, window glass, hover, shadows, borders and Christmas decoration settings. Unsaved editor previews are excluded."
    )]
    async fn get_theme_tokens(&self) -> Out {
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let name = cfg.settings.theme;
        match theme::load(self.home.shared_dir(), &name) {
            Ok(tokens) => ok(json!({"theme": name, "tokens": tokens})),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Edit theme tokens using key=value strings. Built-ins are copied to <name>-custom. Artwork keys under artwork.* are wallpaper, sidebar, toolbar, folder, agent, claude, codex, shell (filenames in themes/artwork), desktop (bool), inset (0-64), opacity, x, y (0-1), blur (0-16), scale (1-4). Layout keys under layout.* are quest_roster and quest_motion (bool), terminal_opacity (0.25-1), phone_inbox, sidebar_right and editor_left (bool), status_position (top|bottom|hidden, requires settings.bottom_bar), pattern (plain|blueprint|orbit|horizon|confetti|circuit), pattern_strength (0-1), pattern_scale (0.5-3), scene (off|skyline|saturn|peaks|radar|arcade|beach), comic_cards (bool), tab_style (pill|block|underline), workspace_padding (0-48), card_gap and board_gap (0-32). For lights set window.glass=true, window.christmas_lights=true and window.decoration=garland|icicles|stars|baubles|snowflakes|lanterns|bells. window.blink_lights is boolean. These window fields use 0-100: glass_opacity, diffusion, light_brightness, hover_opacity, button_opacity, glass_reflection, button_shadow, card_shadow, button_border, card_border, card_glow. See get_theme_tokens and schema/theme.schema.json."
    )]
    async fn set_theme_tokens(&self, Parameters(a): Parameters<ThemeTokensArg>) -> Out {
        let cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let mut name = a.theme.unwrap_or(cfg.settings.theme.clone());
        if name == "default" && !theme::file_path(self.home.shared_dir(), &name).exists() {
            name = "midnight".into();
        }
        let base = match theme::load(self.home.shared_dir(), &name) {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        let mut switched = false;
        if theme::is_builtin(&name) && !theme::file_path(self.home.shared_dir(), &name).exists() {
            name = format!("{name}-custom");
            switched = true;
        }
        let ops: Result<Vec<Op>, _> = a.tokens.iter().map(|c| parse_op(c)).collect();
        let ops = match ops {
            Ok(o) => o,
            Err(e) => return fail(e),
        };
        let mut t: theme::Theme = match edit::apply(&base, &ops) {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        t.name = name.clone();
        if let Err(e) = theme::save(self.home.shared_dir(), &t) {
            return fail(e);
        }
        if switched || cfg.settings.theme != name {
            let _lock = match self.home.lock() {
                Ok(l) => l,
                Err(e) => return fail(e),
            };
            let mut c = match self.load() {
                Ok(c) => c,
                Err(e) => return fail(e),
            };
            c.settings.theme = name.clone();
            if let Err(e) = self.save(&c) {
                return fail(e);
            }
        }
        ok(json!({ "ok": true, "theme": name }))
    }

    #[tool(
        description = "Claude Code and Codex sessions on this PC (newest first, with their folder and which panes already use them) and local Ollama models."
    )]
    async fn discover_sessions(&self) -> Out {
        match self.load() {
            Ok(c) => ok(serde_json::to_value(discover::discover(&c)).unwrap_or_default()),
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Add a discovered session (or Ollama model) as a pane of a space: resumes it in its folder, with the right Claude config profile."
    )]
    async fn add_discovered(&self, Parameters(a): Parameters<AddFoundArg>) -> Out {
        let _lock = match self.home.lock() {
            Ok(l) => l,
            Err(e) => return fail(e),
        };
        let mut cfg = match self.load() {
            Ok(c) => c,
            Err(e) => return fail(e),
        };
        let Some(f) = discover::discover(&cfg).into_iter().find(|f| f.id == a.id) else {
            return fail(format!("'{}' was not found (run discover_sessions)", a.id));
        };
        let id = match discover::add_to_space(&mut cfg, &f, &a.space) {
            Ok(i) => i,
            Err(e) => return fail(e),
        };
        match self.save(&cfg) {
            Ok(()) => {
                ok(json!({ "ok": true, "pane": format!("{}/{id}", a.space), "title": f.title }))
            }
            Err(e) => fail(e),
        }
    }

    #[tool(
        description = "Check a whole config (TOML text) without saving it. Returns the problems found."
    )]
    async fn validate(&self, Parameters(a): Parameters<ValidateArg>) -> Out {
        match store::parse_and_validate(&a.toml) {
            Ok(c) => ok(json!({ "valid": true, "spaces": c.spaces.len() })),
            Err(e) => ok(json!({ "valid": false, "problems": format!("{e:#}") })),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for AgentDeckMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("agentdeck", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "AgentDeck groups terminals, coding agents and dev servers into spaces. Read with \
                 get_config/list_spaces/get_schema; change with upsert_space, upsert_pane, set, \
                 set_startup, set_profile; run with start/stop/status/read_pane_output. Ask the \
                 person before deleting (delete needs confirm: true). Never put secrets in the \
                 config: use env_from = {NAME = \"secret:<credential>\"}. show_editor opens a form \
                 in the AgentDeck window for the person. Browsers: browser_open (a tab in a space \
                 of the window, or headless), then browser_read / browser_click / browser_type / \
                 browser_screenshot / browser_console / browser_network / browser_cdp; \
                 browser_devtools gives the DevTools address for Playwright or Chrome DevTools MCP.",
            )
    }
}

pub fn run(home: Home) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let home_dir = home.dir.clone();
    rt.block_on(async move {
        let server = AgentDeckMcp::new(home)
            .serve(rmcp::transport::stdio())
            .await?;
        server.waiting().await?;
        // the agent is gone: the headless browsers it opened (and didn't close) go too
        for (id, pid) in HEADLESS.lock().map(|l| l.clone()).unwrap_or_default() {
            // still this agent's browser (same process), not a newer one with the same name
            let ours = cdp::browsers_listed(&home_dir)
                .iter()
                .any(|b| b.id == id && b.pid == pid);
            if ours {
                let _ = cdp::close_headless(&home_dir, &id);
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cli_tool_guards_what_it_runs() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(cli_refused(&a(&["phone", "pair"])).is_some());
        assert!(cli_refused(&a(&["console", "attach", "x/y"])).is_some());
        assert!(cli_refused(&a(&["exec-pane", "x/y"])).is_some());
        assert!(cli_refused(&a(&["template", "list"])).is_none());
        assert!(cli_needs_confirm(&a(&["rm", "web"])));
        assert!(cli_needs_confirm(&a(&["template", "rm", "mine"])));
        assert!(cli_needs_confirm(&a(&["task", "discard", "t"])));
        assert!(cli_needs_confirm(&a(&["update"])));
        assert!(!cli_needs_confirm(&a(&["update", "--check"])));
        assert!(!cli_needs_confirm(&a(&["forward", "list"])));
        assert!(cli_needs_confirm(&a(&["stop", "--all"])));
        assert!(!cli_needs_confirm(&a(&["stop", "web/api"])));
        // the global --json can come first: it hides nothing
        assert!(cli_refused(&a(&["--json", "phone", "pair"])).is_some());
        assert!(cli_needs_confirm(&a(&["--json", "task", "discard", "t"])));
        assert!(cli_needs_confirm(&a(&["--json", "update"])));
    }
}
