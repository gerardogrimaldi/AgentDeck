//! `agentdeck` — command line for AgentDeck. Every command that prints data takes `--json`.
//! See docs/AI-INTERFACE.md.

mod extra;
mod mcp;

use agentdeck_core::edit::{apply_to_target, parse_op, Op};
mod attach;
use agentdeck_core::import::import_file;
use agentdeck_core::launch::resolve;
use agentdeck_core::supervise::Supervisor;
use agentdeck_core::util::split_command;
use agentdeck_core::*;
use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "agentdeck", version, about = "Spaces of terminals, coding agents and dev servers.", long_about = None)]
struct Cli {
    /// Machine-readable output.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create the config folder (config, AGENTS.md, schema) if missing: Documents\AgentDeck on Windows, ~/.config/agentdeck on Linux, ~/Library/Application Support/AgentDeck on macOS.
    Init,
    /// Print the config folder.
    Path,
    /// Print the whole config.
    Get,
    /// Check the config (or another file) without changing anything.
    Validate { file: Option<PathBuf> },
    /// Print the JSON Schema of the config.
    Schema,
    /// Spaces: list, add, remove.
    #[command(subcommand)]
    Space(SpaceCmd),
    /// Space templates: list, save a space as one, remove one of yours.
    #[command(subcommand)]
    Template(TemplateCmd),
    /// Keep the config the same on several PCs through a folder you sync (OneDrive, git…).
    #[command(subcommand)]
    Sync(SyncCmd),
    /// Port forwards of a space (ssh -L kept running): add, list, remove.
    #[command(subcommand)]
    Forward(ForwardCmd),
    /// Panes: list, add, remove.
    #[command(subcommand)]
    Pane(PaneCmd),
    /// Themes: list, use, new, set tokens.
    #[command(subcommand)]
    Theme(ThemeCmd),
    /// Named env sets (e.g. CLAUDE_CONFIG_DIR per account).
    #[command(subcommand)]
    Profile(ProfileCmd),
    /// Accounts: the Claude / Codex logins your spaces can use (profiles), and who is logged in.
    #[command(subcommand)]
    Account(AccountCmd),
    /// Change any field: `set my-game/api startup.restart=always color=#ff0000 tags+=web -icon`.
    /// Target "settings" edits app settings.
    Set {
        target: String,
        #[arg(required = true, allow_hyphen_values = true)]
        changes: Vec<String>,
    },
    /// Turn autostart on/off for a space or pane.
    Autostart { target: Target, state: OnOff },
    /// Remove a space or a pane.
    Rm {
        target: Target,
        #[arg(long)]
        yes: bool,
    },
    /// Open a space (or one pane) in the AgentDeck window (on Windows, Windows Terminal when set so), dependencies first.
    Start {
        target: Target,
        /// Only panes marked autostart (whole space only).
        #[arg(long)]
        autostart_only: bool,
        /// Don't also start what the pane depends on.
        #[arg(long)]
        no_deps: bool,
        /// Show what would run.
        #[arg(long)]
        dry_run: bool,
    },
    /// Stop a running pane, a whole space, or everything (--all).
    Stop {
        target: Option<Target>,
        #[arg(long)]
        all: bool,
        /// Kill right away instead of asking politely (Ctrl+C) first.
        #[arg(long)]
        force: bool,
    },
    /// What is running now (started by AgentDeck).
    Status,
    /// Show what a pane would run (secrets hidden).
    Resolve { target: Target },
    /// Import old .bat/.cmd/.ps1 launchers. Prints the result; writes only with --write.
    Import {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long)]
        write: bool,
    },
    /// Agent sessions and local models found on this PC (Claude Code, Codex, Ollama).
    /// With --add N --space S: add result number N (or a session id) as a pane of space S.
    Discover {
        #[arg(long)]
        add: Option<String>,
        #[arg(long)]
        space: Option<String>,
    },
    /// Update AgentDeck from GitHub Releases (verifies the download's SHA-256).
    Update {
        /// Only say whether a new version exists.
        #[arg(long)]
        check: bool,
    },
    /// Check this PC: programs the panes need, folders, Claude accounts, recent errors.
    Doctor,
    /// Tasks: a git worktree of a space's repo on its own branch, shown under that space.
    #[command(subcommand)]
    Task(TaskCmd),
    /// The phone page: pair a phone with a QR code, list or revoke paired phones.
    #[command(subcommand)]
    Phone(PhoneCmd),
    /// The user manual, or one section of it: `agentdeck manual tabs`. No topic lists them.
    Manual { topic: Option<String> },
    /// Consoles inside AgentDeck, for agents driving other agents: start one in the
    /// background, type into it, wait until it goes quiet, read what it shows.
    #[command(subcommand)]
    Console(ConsoleCmd),
    /// Browsers agents can drive (Edge on Windows, Chrome or Chromium elsewhere, through DevTools): a browser tab inside AgentDeck or a
    /// headless one. Open, read, click, type, run JavaScript, take a picture.
    #[command(subcommand)]
    Browser(BrowserCmd),
    /// Run the MCP server on stdio (for Claude Code, Codex, Hermes…): `claude mcp add agentdeck -- agentdeck mcp`.
    Mcp,
    /// Internal: the supervisor that runs inside each terminal tab.
    #[command(hide = true)]
    ExecPane {
        target: Target,
        /// Resume this agent session instead of the one in the config (after a reboot).
        #[arg(long)]
        resume: Option<String>,
    },
    /// Internal: Claude Code's status line in panes AgentDeck starts. Reads what Claude hands
    /// it on stdin and saves the plan limits for the bottom bar; prints nothing.
    #[command(hide = true)]
    Statusline {
        /// The folder to save `<session id>.json` in.
        #[arg(long)]
        dir: PathBuf,
    },
    /// Saved machines: ssh computers added once. Open a terminal on one, or attach to what
    /// runs in tmux there.
    #[command(subcommand)]
    Machine(extra::MachineCmd),
    /// The coding agents: what is installed and signed in, install one, sign in.
    #[command(subcommand)]
    Agent(extra::AgentCmd),
    /// The MCP servers and skills of a space's agents: list, switch off or on, copy.
    #[command(subcommand)]
    Tools(extra::ToolsCmd),
    /// End a pane's console in the AgentDeck window and start it again in its tab.
    Restart { target: String },
    /// Saved Git accounts: list, change, give one to a space.
    #[command(subcommand, name = "git-account")]
    GitAccount(extra::GitAccountCmd),
    /// Tokens, estimated cost and plan limits of the agent consoles (from the window).
    Usage,
    /// Show consoles of a space together, up to four: each argument is a column, commas stack
    /// panes in it. `split web claude=60 server,tests` (=N gives a relative size).
    Split {
        space: String,
        #[arg(required_unless_present = "off")]
        columns: Vec<String>,
        /// Relative widths of the columns, such as 60,40.
        #[arg(long, value_delimiter = ',')]
        widths: Vec<f32>,
        /// Show one console again.
        #[arg(long, conflicts_with_all = ["columns", "widths"])]
        off: bool,
    },
    /// Put a pane's console in a window of its own.
    Popout { target: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Subcommand)]
enum PhoneCmd {
    /// Make a one-time pairing code (good for five minutes) and show it as a QR code.
    Pair,
    /// The paired phones.
    List,
    /// Stop a paired phone from getting in (its id is in `phone list`).
    Revoke { id: String },
    /// Whether the phone page answers at its addresses.
    Status,
    /// Start the phone page again (in the console host).
    Restart,
}

#[derive(Subcommand)]
enum TaskCmd {
    /// Tasks of every space (or one), with their branch and changes.
    List { space: Option<String> },
    /// New task: a worktree beside the repo on branch task/<name>, with an agent in it.
    New {
        /// The space whose repo to branch from.
        space: String,
        name: String,
        /// Branch to start from (default: the repo's current branch).
        #[arg(long)]
        from: Option<String>,
        /// What to start in it.
        #[arg(long, value_enum, default_value = "claude")]
        agent: StarterArg,
        /// Also open a shell in it.
        #[arg(long)]
        shell: bool,
        /// First message for the agent, typed once it settles.
        #[arg(long)]
        prompt: Option<String>,
        /// Only create it, start nothing.
        #[arg(long)]
        no_start: bool,
        /// The account (profile) its agents log in as (default: the repo's space's).
        #[arg(long)]
        account: Option<String>,
        /// Which repository, when the space has several (a name from `task repos`, or a folder).
        #[arg(long)]
        repo: Option<String>,
    },
    /// The git repositories of a space (its folder, the repos under it, its panes' folders).
    Repos { space: String },
    /// Make a git repository in a space that has none (`git init` in its folder, with a first
    /// empty commit), so a task can be made in it.
    Init { space: String },
    /// Merge a task into the branch it came from, then remove it.
    Merge { task: String },
    /// Push the task's branch and open a pull request (GitHub CLI).
    Pr { task: String },
    /// Throw a task away: its folder, its branch and any work in it.
    Discard {
        task: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum StarterArg {
    Claude,
    Codex,
    Shell,
}

#[derive(Subcommand)]
enum BrowserCmd {
    /// The browsers: tabs in the AgentDeck window and headless ones, with their DevTools ports.
    List,
    /// Open a browser: a tab in a space of the window (`--space`), or a headless one.
    Open {
        url: Option<String>,
        /// The space whose tab bar it opens in (the window must be open).
        #[arg(long)]
        space: Option<String>,
        /// Bring the tab to the front.
        #[arg(long)]
        show: bool,
        /// Keep it as a browser pane of the space (saved, there at the next start); without, the
        /// tab is temporary (gone when closed). Only when the person asks for it.
        #[arg(long)]
        keep: bool,
    },
    /// Go to a page.
    Go {
        id: String,
        url: String,
    },
    Back {
        id: String,
    },
    Forward {
        id: String,
    },
    /// The page as text: title, address, visible text.
    Read {
        id: String,
    },
    /// What can be clicked or filled, each with a selector.
    Elements {
        id: String,
    },
    /// Click an element: a CSS selector or the words it shows.
    Click {
        id: String,
        what: String,
    },
    /// Type into an element (a CSS selector or its label/placeholder).
    Type {
        id: String,
        what: String,
        text: String,
        /// Empty it first.
        #[arg(long)]
        clear: bool,
        /// Press Enter after.
        #[arg(long)]
        submit: bool,
    },
    /// Press a key: Enter, Tab, Escape, ArrowDown, Control+a…
    Press {
        id: String,
        key: String,
    },
    /// Scroll down by pixels (negative: up), or to an element.
    Scroll {
        id: String,
        #[arg(long, allow_hyphen_values = true)]
        by: Option<f64>,
        #[arg(long)]
        to: Option<String>,
    },
    /// Wait until an element or a text is on the page.
    Wait {
        id: String,
        what: String,
        #[arg(long, default_value_t = 15)]
        timeout: u64,
    },
    /// Run JavaScript in the page; prints its value.
    Eval {
        id: String,
        js: String,
    },
    /// A PNG of the page.
    Shot {
        id: String,
        file: PathBuf,
        /// The whole page, not only what fits.
        #[arg(long)]
        full: bool,
    },
    /// Console messages and errors of the page.
    Log {
        id: String,
        #[arg(long)]
        clear: bool,
    },
    /// The page's requests: what it loaded and its fetch/XHR calls, failures included.
    Network {
        id: String,
        #[arg(long)]
        clear: bool,
    },
    /// Send any DevTools command (method, params as JSON).
    Cdp {
        id: String,
        method: String,
        params: Option<String>,
    },
    /// Where its DevTools are (for Playwright, Puppeteer, Chrome DevTools MCP).
    Devtools {
        id: String,
    },
    /// Close a tab, or stop a headless browser.
    Close {
        id: String,
    },
}

#[derive(Subcommand)]
enum ConsoleCmd {
    /// Consoles running inside AgentDeck: quiet for how long, ended or not.
    List,
    /// Start a pane inside AgentDeck in the background (the window shows it as a tab).
    /// With --prompt, type that once it settles (an agent's first message).
    Start {
        target: String,
        #[arg(long)]
        prompt: Option<String>,
    },
    /// Take over a console in this terminal: see what it prints and type into it, from any
    /// terminal. Ctrl+\ lets go. The console keeps running, and the AgentDeck window takes it back
    /// by itself when you let go. (Only one viewer at a time: the window lets go while you are in.)
    Attach { target: String },
    /// Print what a console shows: its last lines (scrollback included).
    Read {
        /// space/pane; omitted, the console this runs in.
        target: Option<String>,
        #[arg(long, default_value_t = 60)]
        lines: u32,
    },
    /// Type text into a console and press Enter. `-` reads the text from stdin.
    Send {
        target: String,
        /// The text (several lines go in as one paste).
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
        /// Type it without pressing Enter.
        #[arg(long)]
        no_enter: bool,
        /// Keys to press after the text: enter, esc, tab, ctrl+c, up, down… (repeatable).
        #[arg(long = "key")]
        keys: Vec<String>,
    },
    /// Wait until a console prints nothing for a while (an agent done or waiting for you,
    /// a build finished) or ends. Prints its last lines when --lines is given.
    Wait {
        target: String,
        /// How long without output counts as done.
        #[arg(long, default_value = "5s")]
        quiet: String,
        /// Give up after this long (exit code 2).
        #[arg(long, default_value = "30m")]
        timeout: String,
        #[arg(long, default_value_t = 0)]
        lines: u32,
    },
}

#[derive(Subcommand)]
enum SpaceCmd {
    List,
    Add {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        autostart: bool,
        /// Start from a template (see `agentdeck template list`): its panes come with it.
        #[arg(long)]
        template: Option<String>,
    },
    /// Write a space as a file you can give to someone: no secrets, session ids, git identity or
    /// home folder in it. Others add it with `space import` or by dropping it on the window.
    Export {
        id: String,
        /// The file to write (default: <id>.agentdeck-space.toml here; "-" prints it).
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Add the space(s) of a file made by `space export`.
    Import {
        file: PathBuf,
        /// The id of the space (default: the one in the file; a taken id gets -2, -3…).
        #[arg(long)]
        id: Option<String>,
        /// The project folder of the space on this PC.
        #[arg(long)]
        folder: Option<String>,
    },
}

#[derive(Subcommand)]
enum SyncCmd {
    /// Where this PC's config is, and whether it is shared.
    Status,
    /// Use a synced folder: the config file, themes and templates live there. If it already has
    /// a config (from another PC) that one is used and this PC's is saved in its backups; if not,
    /// this PC's is copied into it. Restart AgentDeck afterwards.
    Use { folder: PathBuf },
    /// Stop sharing on this PC: it gets its own copy of the config again.
    Off,
}

#[derive(Subcommand)]
enum ForwardCmd {
    /// Forward a port of this PC to a port on another machine over ssh: the dev server of a VPS as
    /// localhost here. It starts with the space and starts again when the connection drops.
    Add {
        space: String,
        /// Where to connect: user@host, or a name from your ssh config.
        #[arg(long)]
        ssh: String,
        /// The port on this PC.
        #[arg(long)]
        local: u16,
        /// What it reaches on the other side: host:port or just the port (default: the same port on localhost).
        #[arg(long)]
        remote: Option<String>,
        /// The ssh port, when it is not 22.
        #[arg(long)]
        port: Option<u16>,
        /// Private key file.
        #[arg(long)]
        identity: Option<String>,
    },
    /// The forwards of one space, or of all.
    List { space: Option<String> },
    /// Stop keeping a forward (by its port on this PC).
    Rm { space: String, local: u16 },
}

#[derive(Subcommand)]
enum TemplateCmd {
    /// The templates: those that come with AgentDeck and your own.
    List,
    /// Keep a space (without anything personal) as a template of your own.
    Save {
        space: String,
        /// The template's name.
        name: String,
    },
    /// Remove a template of your own.
    Rm { name: String },
}

#[derive(Subcommand)]
enum PaneCmd {
    List {
        space: String,
    },
    /// Move a pane to another space (a running console keeps running until it is stopped).
    Move {
        /// "space/pane".
        pane: String,
        /// The space to move it to.
        to: String,
    },
    Add(Box<PaneAdd>),
}

#[derive(Args)]
struct PaneAdd {
    space: String,
    id: String,
    #[arg(long)]
    name: Option<String>,
    #[arg(long, value_enum)]
    kind: Option<KindArg>,
    /// A browser pane: the page it opens (makes the pane a web pane).
    #[arg(long)]
    url: Option<String>,
    /// Command line, e.g. "npm run dev".
    #[arg(long, allow_hyphen_values = true)]
    command: Option<String>,
    #[arg(long, value_enum)]
    agent: Option<AgentArg>,
    #[arg(long)]
    resume: Option<String>,
    #[arg(long)]
    model: Option<String>,
    /// Extra agent argument (repeatable).
    #[arg(long = "flag", allow_hyphen_values = true)]
    flags: Vec<String>,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long)]
    cwd: Option<String>,
    #[arg(long)]
    color: Option<String>,
    /// KEY=value (repeatable).
    #[arg(long = "env")]
    env: Vec<String>,
    #[arg(long)]
    autostart: bool,
    #[arg(long)]
    ready_port: Option<u16>,
    #[arg(long)]
    ready_url: Option<String>,
    #[arg(long, value_enum)]
    restart: Option<RestartArg>,
    /// Pane id this one waits for (repeatable).
    #[arg(long = "depends-on")]
    depends_on: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum KindArg {
    Console,
    Agent,
    Server,
    /// A browser tab of the window showing `--url`.
    Web,
}

#[derive(Clone, Copy, ValueEnum)]
enum AgentArg {
    Claude,
    Codex,
    OllamaClaude,
}

#[derive(Clone, Copy, ValueEnum)]
enum RestartArg {
    Never,
    OnFailure,
    Always,
}

#[derive(Subcommand)]
enum ThemeCmd {
    /// Built-in themes and theme files; marks the one in use.
    List,
    /// Switch the window to a theme.
    Use { name: String },
    /// Create a theme file from another one (built-in or file).
    New {
        name: String,
        #[arg(long, default_value = "midnight")]
        from: String,
    },
    /// Change tokens of the theme in use (or --theme): `theme set colors.accent=#FF7A1A shape.radius_panel=12`.
    Set {
        #[arg(required = true, allow_hyphen_values = true)]
        tokens: Vec<String>,
        #[arg(long)]
        theme: Option<String>,
    },
    /// Print a resolved theme (all tokens).
    Show { name: Option<String> },
}

#[derive(Subcommand)]
enum AccountCmd {
    /// Every account with who is logged in to it.
    List,
    /// Add an account: a profile pointing at a new login folder (`~\.claude-<name>`).
    Add {
        name: String,
        /// Which agent it is for.
        #[arg(long, value_enum, default_value = "claude")]
        agent: AccountAgent,
    },
    /// Open a terminal window to log in to an account (Claude: /login inside it; Codex: codex login).
    Login {
        name: String,
        #[arg(long, value_enum, default_value = "claude")]
        agent: AccountAgent,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum AccountAgent {
    Claude,
    Codex,
}

impl From<AccountAgent> for agentdeck_core::accounts::Agent {
    fn from(a: AccountAgent) -> Self {
        match a {
            AccountAgent::Claude => agentdeck_core::accounts::Agent::Claude,
            AccountAgent::Codex => agentdeck_core::accounts::Agent::Codex,
        }
    }
}

#[derive(Subcommand)]
enum ProfileCmd {
    List,
    /// Set variables: `profile set work CLAUDE_CONFIG_DIR=~\.claude-work`.
    Set {
        name: String,
        #[arg(required = true)]
        vars: Vec<String>,
    },
    Rm {
        name: String,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            if json {
                println!("{}", json!({ "ok": false, "error": format!("{e:#}") }));
            } else {
                eprintln!("error: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

fn out(json: bool, value: serde_json::Value, human: impl FnOnce() -> String) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
    } else {
        let h = human();
        if !h.is_empty() {
            println!("{h}");
        }
    }
}

fn ok(json: bool, msg: String) {
    out(json, json!({ "ok": true, "message": msg }), || msg.clone());
}

fn run(cli: Cli) -> Result<ExitCode> {
    let json = cli.json;
    let home = Home::locate()?;
    match cli.cmd {
        Cmd::Init => {
            home.ensure()?;
            ok(json, format!("ready: {}", home.dir.display()));
        }
        Cmd::Path => out(
            json,
            json!({ "home": home.dir, "config": home.config_path(), "sync": home.sync }),
            || home.dir.display().to_string(),
        ),
        Cmd::Get => {
            let cfg = home.load()?;
            out(json, serde_json::to_value(&cfg)?, || {
                store::render(&cfg).unwrap_or_default()
            });
        }
        Cmd::Validate { file } => {
            let path = file.unwrap_or_else(|| home.config_path());
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            match store::parse_and_validate(&text) {
                Ok(cfg) => {
                    let panes: usize = cfg.spaces.iter().map(|s| s.panes.len()).sum();
                    ok(
                        json,
                        format!("valid: {} space(s), {panes} pane(s)", cfg.spaces.len()),
                    );
                }
                Err(e) => {
                    out(
                        json,
                        json!({ "ok": false, "error": format!("{e:#}") }),
                        || format!("{e:#}"),
                    );
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        Cmd::Schema => println!("{}", schema::config_schema_json()),
        Cmd::Space(SpaceCmd::List) => {
            let cfg = home.load()?;
            let v: Vec<_> = cfg
                .spaces
                .iter()
                .map(|s| json!({ "id": s.id, "name": s.display_name(), "folder": s.folder, "color": s.color,
                                 "autostart": s.startup.autostart, "panes": s.panes.iter().map(|p| &p.id).collect::<Vec<_>>() }))
                .collect();
            out(json, json!(v), || {
                cfg.spaces
                    .iter()
                    .map(|s| {
                        format!(
                            "{:<20} {:<28} {} pane(s){}",
                            s.id,
                            s.display_name(),
                            s.panes.len(),
                            if s.startup.autostart {
                                "  [autostart]"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        Cmd::Space(SpaceCmd::Add {
            id,
            name,
            folder,
            color,
            icon,
            tags,
            autostart,
            template,
        }) => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            if cfg.space(&id).is_some() {
                bail!("space '{id}' already exists (use `agentdeck set {id} …` to change it)");
            }
            let mut s = match &template {
                Some(tn) => {
                    let all = agentdeck_core::share::all_templates(home.shared_dir());
                    let Some(t) = agentdeck_core::share::find_template(&all, tn) else {
                        bail!(
                            "no template '{tn}' (have: {})",
                            all.iter()
                                .map(|t| t.id.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                    };
                    let (s, notes) = agentdeck_core::share::space_from_template(
                        &cfg,
                        t,
                        &id,
                        name.as_deref(),
                        folder.as_deref(),
                    )?;
                    for n in notes {
                        eprintln!("note: {n}");
                    }
                    s
                }
                None => Space {
                    id: id.clone(),
                    name,
                    folder,
                    ..Default::default()
                },
            };
            if color.is_some() {
                s.color = color;
            }
            if icon.is_some() {
                s.icon = icon;
            }
            if !tags.is_empty() {
                s.tags = tags;
            }
            if autostart {
                s.startup.autostart = true;
            }
            let panes = s.panes.len();
            cfg.spaces.push(s);
            home.save(&cfg)?;
            ok(
                json,
                match template {
                    Some(t) => {
                        format!("added space '{id}' from the template '{t}' ({panes} pane(s))")
                    }
                    None => format!("added space '{id}'"),
                },
            );
        }
        Cmd::Space(SpaceCmd::Export { id, output }) => {
            let cfg = home.load()?;
            let shared =
                agentdeck_core::share::export_space(&cfg, &id, &agentdeck_core::util::expand("~"))?;
            for n in &shared.notes {
                eprintln!("note: {n}");
            }
            match output.as_deref() {
                Some("-") => print!("{}", shared.text),
                o => {
                    let path = PathBuf::from(
                        o.map(str::to_string)
                            .unwrap_or_else(|| format!("{id}.agentdeck-space.toml")),
                    );
                    std::fs::write(&path, &shared.text)
                        .with_context(|| format!("writing {}", path.display()))?;
                    ok(json, format!("wrote {}", path.display()));
                }
            }
        }
        Cmd::Space(SpaceCmd::Import { file, id, folder }) => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let r = agentdeck_core::share::import_spaces(
                &mut cfg,
                &text,
                &agentdeck_core::share::ImportOpts {
                    id: id.as_deref(),
                    folder: folder.as_deref(),
                },
            )?;
            home.save(&cfg)?;
            for n in &r.notes {
                eprintln!("note: {n}");
            }
            ok(json, format!("added {}", r.ids.join(", ")));
        }
        Cmd::Sync(SyncCmd::Status) => {
            let pointer = store::sync_pointer();
            out(
                json,
                json!({ "synced": home.sync.is_some(), "folder": home.sync, "config": home.config_path(), "local": home.dir, "pointer": pointer }),
                || {
                    match &home.sync {
                    Some(s) => format!(
                        "synced: the config, themes and templates are in {}\nthis PC keeps its state, logs and backups in {}",
                        s.display(),
                        home.dir.display()
                    ),
                    None => format!(
                        "not synced: everything is in {}\n(agentdeck sync use <folder> to share the config through a folder)",
                        home.dir.display()
                    ),
                }
                },
            );
        }
        Cmd::Sync(SyncCmd::Use { folder }) => {
            let pointer =
                store::sync_pointer().context("could not find this PC's local app data folder")?;
            for n in agentdeck_core::sync::use_folder(&home, &folder, &pointer)? {
                println!("{n}");
            }
        }
        Cmd::Sync(SyncCmd::Off) => {
            let pointer =
                store::sync_pointer().context("could not find this PC's local app data folder")?;
            for n in agentdeck_core::sync::stop(&home, &pointer)? {
                println!("{n}");
            }
        }
        Cmd::Forward(ForwardCmd::Add {
            space,
            ssh,
            local,
            remote,
            port,
            identity,
        }) => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let s = cfg
                .space_mut(&space)
                .with_context(|| format!("no space '{space}'"))?;
            let pane = forward_pane(Forward {
                ssh,
                local,
                remote: remote.unwrap_or_else(|| format!("localhost:{local}")),
                port,
                identity,
            });
            if s.pane(&pane.id).is_some() {
                bail!("space '{space}' already forwards port {local} (agentdeck forward rm {space} {local})");
            }
            let id = pane.id.clone();
            s.panes.push(pane);
            home.save(&cfg)?;
            ok(
                json,
                format!("forwarding localhost:{local} in '{space}' (pane {id}; starts with the space, `agentdeck start {space}/{id}` now)"),
            );
        }
        Cmd::Forward(ForwardCmd::List { space }) => {
            let cfg = home.load()?;
            let mut rows = Vec::new();
            for s in cfg
                .spaces
                .iter()
                .filter(|s| space.as_deref().is_none_or(|x| x == s.id))
            {
                for p in &s.panes {
                    if let Some(f) = &p.forward {
                        rows.push((s.id.clone(), p.id.clone(), f.clone()));
                    }
                }
            }
            out(
                json,
                json!(rows.iter().map(|(s, p, f)| json!({ "space": s, "pane": p, "local": f.local, "ssh": f.ssh, "remote": f.remote })).collect::<Vec<_>>()),
                || {
                    if rows.is_empty() {
                        return "no port forwards".into();
                    }
                    rows.iter()
                        .map(|(s, _, f)| format!("{s:<16} localhost:{:<6} -> {} {}", f.local, f.ssh, f.remote))
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            );
        }
        Cmd::Forward(ForwardCmd::Rm { space, local }) => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let s = cfg
                .space_mut(&space)
                .with_context(|| format!("no space '{space}'"))?;
            let before = s.panes.len();
            s.panes
                .retain(|p| p.forward.as_ref().is_none_or(|f| f.local != local));
            if s.panes.len() == before {
                bail!("'{space}' does not forward port {local}");
            }
            home.save(&cfg)?;
            ok(
                json,
                format!("no longer forwarding localhost:{local} in '{space}'"),
            );
        }
        Cmd::Template(TemplateCmd::List) => {
            let all = agentdeck_core::share::all_templates(home.shared_dir());
            let v: Vec<_> = all
                .iter()
                .map(|t| json!({ "id": t.id, "name": t.name, "description": t.description, "builtin": t.builtin }))
                .collect();
            out(json, json!(v), || {
                all.iter()
                    .map(|t| {
                        format!(
                            "{:<16} {:<18} {}{}",
                            t.id,
                            t.name,
                            t.description,
                            if t.builtin { "" } else { "  [yours]" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        Cmd::Template(TemplateCmd::Save { space, name }) => {
            let cfg = home.load()?;
            let shared = agentdeck_core::share::export_space(
                &cfg,
                &space,
                &agentdeck_core::util::expand("~"),
            )?;
            for n in &shared.notes {
                eprintln!("note: {n}");
            }
            let id = agentdeck_core::share::save_template(home.shared_dir(), &name, &shared.text)?;
            ok(json, format!("saved the template '{id}' (use it with: agentdeck space add <id> --template {id})"));
        }
        Cmd::Template(TemplateCmd::Rm { name }) => {
            agentdeck_core::share::remove_template(home.shared_dir(), &name)?;
            ok(json, format!("removed the template '{name}'"));
        }
        Cmd::Pane(PaneCmd::Move { pane, to }) => {
            let (s, p) = pane
                .split_once('/')
                .context("name the pane as space/pane")?;
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let id = cfg.move_pane(s, p, &to).map_err(anyhow::Error::msg)?;
            home.save(&cfg)?;
            println!("moved {pane} to {to}/{id}");
        }
        Cmd::Pane(PaneCmd::List { space }) => {
            let cfg = home.load()?;
            let s = cfg
                .space(&space)
                .with_context(|| format!("no space '{space}'"))?;
            out(json, serde_json::to_value(&s.panes)?, || {
                s.panes
                    .iter()
                    .map(|p| {
                        let what = match (&p.forward, &p.agent, &p.command) {
                            (Some(f), _, _) => {
                                format!("forward localhost:{} -> {} {}", f.local, f.ssh, f.remote)
                            }
                            (None, Some(a), _) => format!("agent {:?}", a.kind).to_lowercase(),
                            (None, None, Some(c)) => c.join(" "),
                            _ => p.url.clone().unwrap_or_else(|| "shell".into()),
                        };
                        format!(
                            "{:<18} {:<8} {}{}",
                            p.id,
                            format!("{:?}", p.kind).to_lowercase(),
                            what,
                            if p.startup.autostart {
                                "  [autostart]"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        Cmd::Pane(PaneCmd::Add(a)) => {
            let a = *a;
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let space_id = a.space.clone();
            let pane = build_pane(a)?;
            let id = pane.id.clone();
            let s = cfg
                .space_mut(&space_id)
                .with_context(|| format!("no space '{space_id}'"))?;
            if s.pane(&id).is_some() {
                bail!("pane '{id}' already exists in '{space_id}'");
            }
            s.panes.push(pane);
            home.save(&cfg)?;
            ok(json, format!("added pane '{space_id}/{id}'"));
        }
        Cmd::Theme(t) => theme_cmd(&home, t, json)?,
        Cmd::Machine(c) => extra::machine(&home, c, json)?,
        Cmd::Agent(c) => extra::agent(&home, c, json)?,
        Cmd::Tools(c) => extra::tools(&home, c, json)?,
        Cmd::Restart { target } => {
            extra::pane_target(&home, &target)?;
            extra::to_window(&home, store::Request::Restart { target })?;
            ok(json, "asked the AgentDeck window".to_string());
        }
        Cmd::GitAccount(c) => extra::git_account(&home, c, json)?,
        Cmd::Usage => extra::usage(&home, json)?,
        Cmd::Split {
            space,
            columns,
            widths,
            off: _,
        } => {
            let req = extra::split(&home, &space, &columns, widths)?;
            extra::to_window(&home, req)?;
            ok(json, "asked the AgentDeck window".to_string());
        }
        Cmd::Popout { target } => {
            extra::pane_target(&home, &target)?;
            extra::to_window(&home, store::Request::PopOut { target })?;
            ok(json, "asked the AgentDeck window".to_string());
        }
        Cmd::Account(AccountCmd::List) => {
            let cfg = home.load()?;
            let list = agentdeck_core::accounts::list(&cfg);
            out(
                json,
                json!(list
                    .iter()
                    .map(|a| json!({
                        "name": a.name,
                        "claude": a.claude_dir, "claude_login": a.claude_login,
                        "codex": a.codex_dir, "codex_login": a.codex_login,
                    }))
                    .collect::<Vec<_>>()),
                || {
                    if list.is_empty() {
                        "no accounts: agentdeck account add <name> --agent claude".to_string()
                    } else {
                        list.iter()
                            .map(|a| format!("{}  {}", a.name, a.login_text()))
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                },
            );
        }
        Cmd::Account(AccountCmd::Add { name, agent }) => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let (n, dir) = agentdeck_core::accounts::add(&mut cfg, &name, agent.into())?;
            home.save(&cfg)?;
            println!(
                "added account {n} ({}); log in with: agentdeck account login {n}",
                dir.display()
            );
        }
        Cmd::Account(AccountCmd::Login { name, agent }) => {
            let cfg = home.load()?;
            let agent: agentdeck_core::accounts::Agent = agent.into();
            let dir = cfg
                .profiles
                .get(&name)
                .and_then(|v| v.get(agent.var()))
                .with_context(|| format!("account {name} has no {} login folder", agent.name()))?;
            agentdeck_core::accounts::open_login(agent, dir)?;
            println!("a terminal window opened: log in to {} there", agent.name());
        }
        Cmd::Profile(ProfileCmd::List) => {
            let cfg = home.load()?;
            out(json, serde_json::to_value(&cfg.profiles)?, || {
                cfg.profiles
                    .iter()
                    .map(|(n, vars)| {
                        format!(
                            "{n}: {}",
                            vars.keys().cloned().collect::<Vec<_>>().join(", ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        Cmd::Profile(ProfileCmd::Set { name, vars }) => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let entry = cfg.profiles.entry(name.clone()).or_default();
            for kv in vars {
                let (k, v) = kv
                    .split_once('=')
                    .with_context(|| format!("'{kv}' is not KEY=value"))?;
                if v.is_empty() {
                    entry.remove(k);
                } else {
                    entry.insert(k.to_string(), v.to_string());
                }
            }
            home.save(&cfg)?;
            ok(json, format!("profile '{name}' saved"));
        }
        Cmd::Profile(ProfileCmd::Rm { name }) => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            if cfg.profiles.remove(&name).is_none() {
                bail!("no profile '{name}'");
            }
            home.save(&cfg)?;
            ok(json, format!("profile '{name}' removed"));
        }
        Cmd::Set { target, changes } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let ops: Vec<Op> = changes.iter().map(|c| parse_op(c)).collect::<Result<_>>()?;
            apply_to_target(&mut cfg, &target, &ops)?;
            home.save(&cfg)?;
            ok(json, format!("updated {target}"));
        }
        Cmd::Autostart { target, state } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let v = matches!(state, OnOff::On).to_string();
            apply_to_target(
                &mut cfg,
                &target.to_string(),
                &[Op::Set("startup.autostart".into(), v.clone())],
            )?;
            home.save(&cfg)?;
            ok(
                json,
                format!(
                    "autostart {} for {target}",
                    if v == "true" { "on" } else { "off" }
                ),
            );
        }
        Cmd::Rm { target, yes } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            if !yes {
                bail!("this removes {target} from the config; run again with --yes (a backup is kept)");
            }
            match &target.pane {
                None => {
                    let before = cfg.spaces.len();
                    cfg.spaces.retain(|s| s.id != target.space);
                    if cfg.spaces.len() == before {
                        bail!("no space '{}'", target.space);
                    }
                }
                Some(p) => {
                    let s = cfg
                        .space_mut(&target.space)
                        .with_context(|| format!("no space '{}'", target.space))?;
                    let before = s.panes.len();
                    s.panes.retain(|x| &x.id != p);
                    if s.panes.len() == before {
                        bail!("no pane '{p}' in '{}'", target.space);
                    }
                }
            }
            home.save(&cfg)?;
            ok(json, format!("removed {target}"));
        }
        Cmd::Start {
            target,
            autostart_only,
            no_deps,
            dry_run,
        } => {
            let cfg = home.load()?;
            // Panes that open inside the window go through the window.
            let order = launch::plan_start(&cfg, &target, autostart_only, !no_deps)?;
            let embedded: Vec<String> = order
                .iter()
                .filter(|(s, p)| {
                    launch::resolve(&cfg, s, p).is_ok_and(|x| x.open_in == OpenIn::Embedded)
                })
                .map(|(s, p)| format!("{s}/{p}"))
                .collect();
            if !embedded.is_empty() && !dry_run {
                let req = store::Request::Start {
                    target: target.to_string(),
                    autostart_only,
                };
                if live::app_running() {
                    home.push_request(&req)?;
                    ok(
                        json,
                        format!("asked the AgentDeck window to start {target}"),
                    );
                } else {
                    let app = agentdeck_core::util::current_exe()?
                        .with_file_name(agentdeck_core::util::APP_EXE);
                    let mut cmd = std::process::Command::new(&app);
                    cmd.args(["--start", &target.to_string()]);
                    if autostart_only {
                        cmd.arg("--autostart-only");
                    }
                    cmd.spawn()
                        .with_context(|| format!("opening {}", app.display()))?;
                    ok(
                        json,
                        format!("opened the AgentDeck window to start {target}"),
                    );
                }
                return Ok(ExitCode::SUCCESS);
            }
            let exe = agentdeck_core::util::current_exe()?;
            let running = live::Live::new()?.running_targets();
            let windows = launch::start(
                &cfg,
                &target,
                autostart_only,
                !no_deps,
                &running,
                &exe,
                dry_run,
            )?;
            let skipped: Vec<&String> = running
                .iter()
                .filter(|t| t.starts_with(&format!("{}/", target.space)))
                .collect();
            if windows.is_empty() {
                ok(
                    json,
                    format!(
                        "nothing to start in {target} (already running: {})",
                        skipped.len()
                    ),
                );
                return Ok(ExitCode::SUCCESS);
            }
            out(
                json,
                json!({ "ok": true, "dry_run": dry_run, "windows": windows, "already_running": skipped }),
                || {
                    let mut lines: Vec<String> = windows
                        .iter()
                        .map(|w| {
                            let list = w
                                .specs
                                .iter()
                                .map(|s| format!("  {}  →  {}", s.target, s.argv.join(" ")))
                                .collect::<Vec<_>>()
                                .join("\n");
                            format!(
                                "{}{}:\n{list}",
                                if dry_run { "[dry run] " } else { "started " },
                                w.space
                            )
                        })
                        .collect();
                    if !skipped.is_empty() {
                        lines.push(format!(
                            "already running (skipped): {}",
                            skipped
                                .iter()
                                .map(|s| s.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    lines.join("\n")
                },
            );
        }
        Cmd::Stop { target, all, force } => {
            // Panes inside the window get a gentle stop there (Ctrl+C, then force after stop_timeout).
            if let (Some(t), false, false) = (&target, all, force) {
                let cfg = home.load()?;
                let embedded = match &t.pane {
                    Some(p) => launch::resolve(&cfg, &t.space, p)
                        .is_ok_and(|x| x.open_in == OpenIn::Embedded),
                    None => cfg.space(&t.space).is_some_and(|s| {
                        s.panes.iter().any(|p| {
                            launch::resolve(&cfg, &s.id, &p.id)
                                .is_ok_and(|x| x.open_in == OpenIn::Embedded)
                        })
                    }),
                };
                if embedded && live::app_running() {
                    home.push_request(&store::Request::Stop {
                        target: t.to_string(),
                        force: false,
                    })?;
                    ok(
                        json,
                        format!("asked the AgentDeck window to stop {t} (use --force to kill now)"),
                    );
                    return Ok(ExitCode::SUCCESS);
                }
            }
            // tell the window first, so it doesn't report the end as a crash
            if let (Some(t), true, true) = (&target, force, live::app_running()) {
                home.push_request(&store::Request::Stop {
                    target: t.to_string(),
                    force: true,
                })?;
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
            let mut l = live::Live::new()?;
            let n = match (&target, all) {
                (_, true) => l.stop_space(None),
                (Some(t), _) if t.pane.is_some() => l.stop(&t.to_string()),
                (Some(t), _) => l.stop_space(Some(&t.space)),
                (None, false) => bail!("give a <space>[/<pane>] or --all"),
            };
            // 0 here with --force: the window closed it already
            let message = match (&target, force, n) {
                (Some(t), true, 0) => format!("stopped {t}"),
                _ => format!("stopped {n} process(es)"),
            };
            ok(json, message);
        }
        Cmd::Console(c) => return console_cmd(&home, json, c),
        Cmd::Browser(c) => return browser_cmd(&home, json, c),
        Cmd::Manual { topic } => {
            let (intro, all) = manual::sections();
            match topic {
                None => out(
                    json,
                    json!({ "intro": intro, "sections": all.iter().map(|s| json!({ "topic": s.slug(), "title": s.title })).collect::<Vec<_>>() }),
                    || {
                        let mut t = format!("{intro}\n\nSections (agentdeck manual <topic>):\n");
                        for s in &all {
                            t.push_str(&format!("  {:<26} {}\n", s.slug(), s.title));
                        }
                        t.trim_end().to_string()
                    },
                ),
                Some(q) => {
                    let s = manual::find(&q)
                        .with_context(|| format!("nothing in the manual about {q:?}"))?;
                    out(
                        json,
                        json!({ "topic": s.slug(), "title": s.title, "text": s.body }),
                        || format!("{}\n\n{}", s.title, s.body),
                    );
                }
            }
        }
        Cmd::Task(c) => return task_cmd(&home, json, c),
        Cmd::Phone(c) => return phone_cmd(&home, json, c),
        Cmd::Status => {
            let cfg = home.load()?;
            let live = live::Live::new()?.scan();
            let rows: Vec<_> = cfg
                .spaces
                .iter()
                .flat_map(|s| s.panes.iter().map(move |p| format!("{}/{}", s.id, p.id)))
                .map(|t| {
                    let l = live.get(&t);
                    json!({ "target": t, "state": l.map(|l| l.state), "supervisor_pid": l.map(|l| l.supervisor_pid), "child_pids": l.map(|l| l.child_pids.clone()) })
                })
                .collect();
            out(json, json!(rows), || {
                rows.iter()
                    .map(|r| {
                        let st = r["state"].as_str().unwrap_or("stopped");
                        let dot = match st {
                            "running" => "●",
                            "waiting" => "◐",
                            _ => "○",
                        };
                        format!("{dot} {:<40} {st}", r["target"].as_str().unwrap_or(""))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        Cmd::Resolve { target } => {
            let cfg = home.load()?;
            let pane = target
                .pane
                .as_deref()
                .context("resolve needs <space>/<pane>")?;
            let spec = resolve(&cfg, &target.space, pane)?;
            out(json, serde_json::to_value(&spec)?, || {
                let mut s = format!(
                    "cwd:  {}\nrun:  {}",
                    spec.cwd.display(),
                    spec.argv.join(" ")
                );
                for (k, v) in &spec.env {
                    s.push_str(&format!("\nenv:  {k}={v}"));
                }
                for (k, c) in &spec.secret_env {
                    s.push_str(&format!("\nenv:  {k}=<secret {c}>"));
                }
                s
            });
        }
        Cmd::Import { files, write } => {
            let mut spaces = Vec::new();
            let mut notes = Vec::new();
            for f in &files {
                let mut r = import_file(f)?;
                spaces.append(&mut r.spaces);
                notes.append(&mut r.notes);
            }
            let preview = Config {
                spaces: spaces.clone(),
                ..Default::default()
            };
            if write {
                let _lock = home.lock()?;
                let mut cfg = home.load()?;
                for mut s in spaces {
                    let base = s.id.clone();
                    let mut n = 2;
                    while cfg.space(&s.id).is_some() {
                        s.id = format!("{base}-{n}");
                        n += 1;
                    }
                    cfg.spaces.push(s);
                }
                home.save(&cfg)?;
            }
            out(
                json,
                json!({ "ok": true, "written": write, "notes": notes, "spaces": preview.spaces }),
                || {
                    let mut s = toml::to_string_pretty(&preview).unwrap_or_default();
                    for n in &notes {
                        s.push_str(&format!("\n# note: {n}"));
                    }
                    s.push_str(if write {
                        "\n# written to the config"
                    } else {
                        "\n# preview only — run again with --write to add these"
                    });
                    s
                },
            );
        }
        Cmd::ExecPane { target, resume } => return exec_pane(&home, &target, resume),
        Cmd::Statusline { dir } => {
            // never fail loudly: Claude would show the error in its status line
            let console = std::env::var("AGENTDECK_CONSOLE").ok();
            let _ = save_claude_limits(&dir, std::io::stdin(), console.as_deref());
        }
        Cmd::Discover { add, space } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let found = discover::discover(&cfg);
            if let Some(which) = add {
                let space = space.context("--add needs --space <space>")?;
                let f = which
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| found.get(n.wrapping_sub(1)))
                    .or_else(|| found.iter().find(|f| f.id == which))
                    .with_context(|| format!("nothing found as '{which}'"))?
                    .clone();
                let id = discover::add_to_space(&mut cfg, &f, &space)?;
                home.save(&cfg)?;
                ok(json, format!("added {space}/{id} ({})", f.title));
                return Ok(ExitCode::SUCCESS);
            }
            out(json, serde_json::to_value(&found)?, || {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                found
                    .iter()
                    .enumerate()
                    .map(|(i, f)| {
                        let age = if f.modified == 0 {
                            String::new()
                        } else {
                            ago(now.saturating_sub(f.modified))
                        };
                        let used = if f.used_by.is_empty() {
                            String::new()
                        } else {
                            format!("  [in {}]", f.used_by.join(", "))
                        };
                        format!(
                            "{:>3}. {:<7} {:<45} {:<8} {}{used}",
                            i + 1,
                            format!("{:?}", f.source).to_lowercase(),
                            f.title.chars().take(45).collect::<String>(),
                            age,
                            f.cwd.as_deref().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n\nAdd one: agentdeck discover --add <number> --space <space>"
            });
        }
        Cmd::Update { .. } if agentdeck_core::packaged::is_packaged() => ok(
            json,
            format!(
                "AgentDeck {} comes from the Microsoft Store, which installs its updates",
                agentdeck_core::update::CURRENT
            ),
        ),
        Cmd::Update { check } => {
            let cur = agentdeck_core::update::CURRENT;
            match agentdeck_core::update::check()? {
                None => ok(json, format!("AgentDeck {cur} is up to date")),
                Some(av) if check => out(
                    json,
                    json!({ "ok": true, "current": cur, "available": av.version, "page": av.page }),
                    || {
                        format!("AgentDeck {} is available (you have {cur}): {}\nInstall it with: agentdeck update", av.version, av.page)
                    },
                ),
                Some(av) => {
                    let dir = agentdeck_core::update::work_dir()?;
                    let last = std::cell::Cell::new(0u64);
                    let progress = |done: u64, total: u64| {
                        let pct = (done * 100).checked_div(total).unwrap_or(0);
                        if !json && pct >= last.get() + 10 {
                            last.set(pct);
                            eprintln!("downloading… {pct}%");
                        }
                    };
                    let zip = agentdeck_core::update::download(&av, &dir, &progress)?;
                    let files = agentdeck_core::update::extract(&zip, &dir)?;
                    let target = agentdeck_core::update::install_dir()?;
                    agentdeck_core::update::install(&files, &target, cur)?;
                    agentdeck_core::update::refresh_registration(&target, &av.version);
                    let _ = std::fs::remove_dir_all(&dir);
                    ok(
                        json,
                        format!(
                            "updated {cur} → {} (restart the AgentDeck window to use it)",
                            av.version
                        ),
                    );
                }
            }
        }
        Cmd::Doctor => {
            let exe_dir = agentdeck_core::util::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|p| p.to_path_buf()));
            let checks = agentdeck_core::doctor::run(&home, exe_dir.as_deref());
            out(json, serde_json::to_value(&checks)?, || {
                agentdeck_core::doctor::render(&checks)
            });
        }
        Cmd::Mcp => {
            home.ensure()?;
            mcp::run(home)?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn build_pane(a: PaneAdd) -> Result<Pane> {
    let mut p = Pane {
        id: a.id,
        name: a.name,
        profile: a.profile,
        cwd: a.cwd,
        color: a.color,
        ..Default::default()
    };
    if let Some(c) = &a.command {
        p.command = Some(split_command(c));
    }
    if let Some(ag) = a.agent {
        p.agent = Some(Agent {
            kind: match ag {
                AgentArg::Claude => AgentKind::Claude,
                AgentArg::Codex => AgentKind::Codex,
                AgentArg::OllamaClaude => AgentKind::OllamaClaude,
            },
            resume: a.resume,
            model: a.model,
            flags: a.flags,
            program: None,
        });
    }
    p.url = a.url.clone();
    p.kind = match a.kind {
        Some(KindArg::Console) => PaneKind::Console,
        Some(KindArg::Agent) => PaneKind::Agent,
        Some(KindArg::Server) => PaneKind::Server,
        Some(KindArg::Web) => PaneKind::Web,
        None if a.url.is_some() => PaneKind::Web,
        None if p.agent.is_some() => PaneKind::Agent,
        None if p.command.is_some() => PaneKind::Server,
        None => PaneKind::Console,
    };
    for kv in a.env {
        let (k, v) = kv
            .split_once('=')
            .with_context(|| format!("--env '{kv}' is not KEY=value"))?;
        p.env.insert(k.into(), v.into());
    }
    p.startup.autostart = a.autostart;
    p.startup.depends_on = a.depends_on;
    if let Some(port) = a.ready_port {
        p.startup.ready = Some(Ready {
            port: Some(port),
            ..Default::default()
        });
    } else if let Some(url) = a.ready_url {
        p.startup.ready = Some(Ready {
            url: Some(url),
            ..Default::default()
        });
    }
    if let Some(r) = a.restart {
        p.startup.restart = match r {
            RestartArg::Never => Restart::Never,
            RestartArg::OnFailure => Restart::OnFailure,
            RestartArg::Always => Restart::Always,
        };
    }
    Ok(p)
}

/// Runs inside a Windows Terminal tab. Keeps the tab open with the reason if it fails.
fn exec_pane(home: &Home, target: &Target, resume: Option<String>) -> Result<ExitCode> {
    // an agent installed after the console host started
    agentdeck_core::setup::refresh_path();
    let interrupted = Arc::new(AtomicBool::new(false));
    {
        let flag = interrupted.clone();
        // The child gets Ctrl+C from the console too; we only remember it was the user.
        let _ = ctrlc::set_handler(move || flag.store(true, Ordering::SeqCst));
    }
    let src = target.to_string();
    let log = |m: &str| {
        eprintln!("\x1b[2m[agentdeck] {m}\x1b[0m");
        agentdeck_core::log::write(&home.dir, &src, m);
    };
    let result = (|| -> Result<i32> {
        let mut cfg = home.load()?;
        let pane = target
            .pane
            .clone()
            .context("exec-pane needs <space>/<pane>")?;
        if let Some(id) = resume.filter(|r| util::is_session_ref(r)) {
            if let Some(a) = cfg
                .spaces
                .iter_mut()
                .find(|s| s.id == target.space)
                .and_then(|s| s.panes.iter_mut().find(|p| p.id == pane))
                .and_then(|p| p.agent.as_mut())
            {
                a.resume = Some(id);
            }
        }
        if let Some(file) = claude_statusline(home, &cfg, &target.space, &pane) {
            if let Some(a) = cfg
                .spaces
                .iter_mut()
                .find(|s| s.id == target.space)
                .and_then(|s| s.panes.iter_mut().find(|p| p.id == pane))
                .and_then(|p| p.agent.as_mut())
            {
                a.flags
                    .extend(["--settings".into(), file.to_string_lossy().into_owned()]);
            }
        }
        let extra = agent_knows_space(home, &cfg, &target.space, &pane);
        if !extra.is_empty() {
            if let Some(a) = cfg
                .spaces
                .iter_mut()
                .find(|s| s.id == target.space)
                .and_then(|s| s.panes.iter_mut().find(|p| p.id == pane))
                .and_then(|p| p.agent.as_mut())
            {
                a.flags.extend(extra);
            }
        }
        if let Some(file) = claude_debug(home, &cfg, &target.space, &pane) {
            if let Some(a) = cfg
                .spaces
                .iter_mut()
                .find(|s| s.id == target.space)
                .and_then(|s| s.panes.iter_mut().find(|p| p.id == pane))
                .and_then(|p| p.agent.as_mut())
            {
                a.flags
                    .extend(["--debug-file".into(), file.to_string_lossy().into_owned()]);
            }
        }
        let spec = resolve(&cfg, &target.space, &pane)?;
        // the note given to the agent is long: the log shows that one was, not its text
        let shown: Vec<String> = spec
            .argv
            .iter()
            .map(|a| {
                if a.starts_with(NOTE_START) {
                    "<note on its space>".to_string()
                } else {
                    a.clone()
                }
            })
            .collect();
        // one line: AgentDeck's own lines are told apart from the program's by their start
        log(&format!(
            "{} → {}",
            target,
            shown.join(" ").replace(['\r', '\n'], " ")
        ));
        Supervisor {
            cfg: &cfg,
            space: target.space.clone(),
            pane,
            interrupted: interrupted.clone(),
            ready_dir: Some(home.ready_dir()),
            log: &log,
        }
        .run()
    })();
    let code = match result {
        Ok(c) => c,
        Err(e) => {
            log(&format!("error: {e:#}"));
            1
        }
    };
    agentdeck_core::log::write(&home.dir, &src, &format!("ended with exit code {code}"));
    if code != 0 && !interrupted.load(Ordering::SeqCst) {
        log(&format!(
            "exited with {code}. Press Enter to close this tab."
        ));
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
    }
    Ok(if code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(code.clamp(1, 255) as u8)
    })
}

/// The debug log a Claude Code pane starting now writes, when the setting asks for one.
fn claude_debug(home: &Home, cfg: &Config, space: &str, pane: &str) -> Option<PathBuf> {
    if !cfg.settings.claude_debug_log {
        return None;
    }
    let p = cfg.space(space)?.pane(pane)?;
    let a = p.agent.as_ref()?;
    if p.remote.is_some()
        || !matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude)
        || a.flags.iter().any(|f| f.starts_with("--debug"))
    {
        return None;
    }
    agentdeck_core::report::claude_debug_file(&home.dir, &format!("{space}/{pane}"))
}

/// How the note given to an agent starts (the log shows it shortened).
const NOTE_START: &str = "You are running inside AgentDeck";

/// What a Claude Code or Codex pane started here gets on top of its own flags: AgentDeck's
/// tools (its MCP server, for this session only, unless it is already set up for it) and, for
/// Claude, a note on the space it is in and its other consoles, so it reads and restarts them
/// instead of starting servers in its own shell. Nothing for other panes, remote ones, or
/// with Settings → agents_know_space off.
fn agent_knows_space(home: &Home, cfg: &Config, space: &str, pane: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !cfg.settings.agents_know_space {
        return out;
    }
    let (Some(s), Some(p)) = (
        cfg.space(space),
        cfg.space(space).and_then(|s| s.pane(pane)),
    ) else {
        return out;
    };
    let Some(a) = p.agent.as_ref() else {
        return out;
    };
    if p.remote.is_some()
        || !matches!(
            a.kind,
            AgentKind::Claude | AgentKind::Codex | AgentKind::OllamaClaude
        )
    {
        return out;
    }
    let Ok(exe) = agentdeck_core::util::current_exe() else {
        return out;
    };
    let cwd = resolve(cfg, space, pane).map(|r| r.cwd).ok();
    match a.kind {
        // Ollama's Claude is Claude Code too (its flags go after `--`)
        AgentKind::Claude | AgentKind::OllamaClaude => {
            let account = resolve(cfg, space, pane)
                .ok()
                .and_then(|r| r.env.get("CLAUDE_CONFIG_DIR").map(PathBuf::from));
            if !a.flags.iter().any(|f| f == "--mcp-config")
                && !claude_has_agentdeck(account.as_deref(), cwd.as_deref())
            {
                let file = home.dir.join("state").join("agentdeck-mcp.json");
                let body = json!({ "mcpServers": { "agentdeck": {
                    "type": "stdio",
                    "command": exe.to_string_lossy(),
                    "args": ["mcp"],
                } } });
                if serde_json::to_vec_pretty(&body)
                    .ok()
                    .and_then(|b| std::fs::write(&file, b).ok())
                    .is_some()
                {
                    out.extend(["--mcp-config".into(), file.to_string_lossy().into_owned()]);
                }
            }
            if !a
                .flags
                .iter()
                .any(|f| f.starts_with("--append-system-prompt"))
            {
                out.extend(["--append-system-prompt".into(), space_note(s, pane, &exe)]);
            }
        }
        AgentKind::Codex
            if !codex_has_agentdeck()
                && !a.flags.iter().any(|f| f.contains("mcp_servers.agentdeck")) =>
        {
            // TOML strings: the path's backslashes doubled
            let path = exe.to_string_lossy().replace('\\', "\\\\");
            out.extend([
                "-c".into(),
                format!("mcp_servers.agentdeck.command=\"{path}\""),
                "-c".into(),
                "mcp_servers.agentdeck.args=[\"mcp\"]".into(),
            ]);
        }
        _ => {}
    }
    out
}

/// The note for an agent pane: where it runs, the other consoles of its space and how to use
/// them. One line, without quotes or `& < > | ^ %`: Claude installed with npm runs through a
/// .cmd file, and cmd.exe would cut the line at a line break or read those as its own.
fn space_note(s: &Space, pane: &str, exe: &std::path::Path) -> String {
    let safe = |t: &str| {
        t.chars()
            .map(|c| match c {
                '"' | '&' | '<' | '>' | '|' | '^' | '%' | '\n' | '\r' => ' ',
                c => c,
            })
            .collect::<String>()
    };
    // the CLI by its full path (it may not be on PATH)
    let cli = if exe.to_string_lossy().contains(' ') {
        format!("agentdeck (the program {})", exe.display())
    } else {
        exe.display().to_string()
    };
    let others: Vec<String> = s
        .panes
        .iter()
        .filter(|p| p.id != pane)
        .map(|p| {
            let what = match (&p.agent, &p.command) {
                (Some(a), _) => format!("{:?} agent", a.kind).to_lowercase(),
                (None, Some(c)) => format!("runs {}", c.join(" ")),
                (None, None) => "a shell".into(),
            };
            let kind = match p.kind {
                PaneKind::Server => "server",
                PaneKind::Agent => "agent",
                PaneKind::Console => "console",
                PaneKind::Web => "browser tab",
            };
            format!("{}/{} ({kind}, {what})", s.id, p.id)
        })
        .collect();
    let mut t = format!(
        "{NOTE_START} (a launcher of consoles), as pane {}/{pane} of the space {}.",
        s.id,
        s.display_name()
    );
    // its repos (what its Git view shows), and the tools to look at them
    let repos: Vec<String> = agentdeck_core::repos::find(s)
        .into_iter()
        .map(|r| r.name)
        .collect();
    if !repos.is_empty() {
        let shown: Vec<&str> = repos.iter().take(15).map(|r| r.as_str()).collect();
        let more = repos.len().saturating_sub(shown.len());
        t.push_str(&format!(
            " Its git repositories: {}{}; the agentdeck MCP tools list_repos, git_status and git_diff show their branch and changes. The agentdeck MCP tool named agentdeck runs any other AgentDeck command.",
            shown.join(", "),
            if more > 0 { format!(" and {more} more") } else { String::new() }
        ));
    }
    // a browser it can use, and show the person
    t.push_str(&format!(
        " For web pages there is a browser you can drive (Edge): the agentdeck MCP tools browser_open (with space {} it opens as a tab of this space in the AgentDeck window, where the person sees it; without, a headless one), browser_read, browser_click, browser_type, browser_screenshot, browser_console, browser_network and browser_cdp (any DevTools command); browser_devtools gives the DevTools address for Playwright or Chrome DevTools MCP; show_image puts a picture, SVG, PDF or HTML file you made in front of the person (a tab of this space). Without the MCP: {cli} browser --help. Use it to check a web app you build (open the dev server's address) instead of asking the person to look.",
        s.id
    ));
    if others.is_empty() {
        t.push_str(" It has no other consoles.");
        return safe(&t);
    }
    t.push_str(&format!(
        " The other consoles of this space, also inside AgentDeck where the person sees them: {}. \
         Use them instead of starting their programs yourself (a server you start in your own shell is hidden from the person and dies with your tool call). \
         To see what one shows: the agentdeck MCP tool read_pane_output, or {cli} console read SPACE/PANE --lines 80 (a console that ended gives its last screen and exit code). \
         To start or restart one (it replaces the old run): {cli} console start SPACE/PANE. \
         To type into one: {cli} console send SPACE/PANE TEXT; to wait until it goes quiet: {cli} console wait SPACE/PANE. \
         Which are running: {cli} console list.",
        others.join("; ")
    ));
    safe(&t)
}

/// AgentDeck's MCP server is already set up for Claude Code here: in the account's
/// `.claude.json` (for everything, or for this folder) or the folder's `.mcp.json`.
fn claude_has_agentdeck(account: Option<&std::path::Path>, cwd: Option<&std::path::Path>) -> bool {
    let read = |p: PathBuf| {
        std::fs::read(p)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    };
    let has = |v: &serde_json::Value| v.get("agentdeck").is_some();
    let home_json = match account {
        Some(d) => d.join(".claude.json"),
        None => PathBuf::from(util::expand("~/.claude.json")),
    };
    if let Some(v) = read(home_json) {
        if has(&v["mcpServers"]) {
            return true;
        }
        if let (Some(cwd), Some(projects)) = (cwd, v["projects"].as_object()) {
            let norm = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase();
            let here = norm(&cwd.to_string_lossy());
            if projects
                .iter()
                .any(|(k, p)| norm(k) == here && has(&p["mcpServers"]))
            {
                return true;
            }
        }
    }
    cwd.and_then(|d| read(d.join(".mcp.json")))
        .is_some_and(|v| has(&v["mcpServers"]))
}

/// AgentDeck's MCP server is already in Codex's config.
fn codex_has_agentdeck() -> bool {
    let dir = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(util::expand("~/.codex")));
    std::fs::read_to_string(dir.join("config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .is_some_and(|t| {
            t.get("mcp_servers")
                .and_then(|m| m.get("agentdeck"))
                .is_some()
        })
}

/// A Claude pane started here hands its plan limits to `agentdeck statusline`: the settings
/// file to pass with `--settings`, written now. None when the bar doesn't show plan use, the
/// pane is not a local Claude, it passes its own `--settings`, or the user has a status line
/// of their own (in the account's or the project's settings): theirs stays.
fn claude_statusline(home: &Home, cfg: &Config, space: &str, pane: &str) -> Option<PathBuf> {
    if !cfg.settings.bar.plan {
        return None;
    }
    let p = cfg.space(space)?.pane(pane)?;
    let a = p.agent.as_ref()?;
    if a.kind != AgentKind::Claude
        || p.remote.is_some()
        || a.flags.iter().any(|f| f == "--settings")
    {
        return None;
    }
    let spec = resolve(cfg, space, pane).ok()?;
    let account = spec
        .env
        .get("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(util::expand("~/.claude")));
    let theirs = [
        account.join("settings.json"),
        spec.cwd.join(".claude").join("settings.json"),
        spec.cwd.join(".claude").join("settings.local.json"),
    ];
    if theirs.iter().any(|f| {
        std::fs::read(f)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .is_some_and(|v| !v["statusLine"].is_null())
    }) {
        return None;
    }
    let dir = home.claude_limits_dir();
    std::fs::create_dir_all(&dir).ok()?;
    prune_old(&dir, std::time::Duration::from_secs(14 * 86_400));
    // Claude runs it through a shell: forward slashes and quotes keep the paths whole
    // (quotes only when needed: in PowerShell a quoted path is a string, not a command)
    let slash = |p: &std::path::Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if s.contains(' ') {
            format!("\"{s}\"")
        } else {
            s
        }
    };
    let exe = agentdeck_core::util::current_exe().ok()?;
    let command = format!("{} statusline --dir {}", slash(&exe), slash(&dir));
    let file = home.dir.join("state").join("claude-statusline.json");
    let body = json!({ "statusLine": { "type": "command", "command": command, "padding": 0 } });
    std::fs::write(&file, serde_json::to_vec_pretty(&body).ok()?).ok()?;
    Some(file)
}

/// Remove files in `dir` not changed for `age`.
fn prune_old(dir: &std::path::Path, age: std::time::Duration) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for e in list.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d > age);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Save the `rate_limits` of what Claude handed its status line as `<dir>/<session id>.json`,
/// and, run in a console of AgentDeck (`console`), which session that console has now as
/// `<dir>/console~<space>~<pane>.txt`: the window resumes that one, whatever else (`/clear`,
/// `/resume`, another Claude in the same folder) happened.
fn save_claude_limits(
    dir: &std::path::Path,
    input: impl std::io::Read,
    console: Option<&str>,
) -> Result<()> {
    let v: serde_json::Value = serde_json::from_reader(input)?;
    let id = v["session_id"].as_str().unwrap_or_default();
    // a session id names a file: nothing else gets through
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Ok(());
    }
    if let Some(file) = console.and_then(agentdeck_core::store::console_session_file) {
        // written every time, not only when the id changes: the window trusts it only when it
        // is newer than the console's start, and a restarted pane resumes the same session
        std::fs::create_dir_all(dir)?;
        std::fs::write(dir.join(file), id)?;
    }
    let limits = &v["rate_limits"];
    if !limits.is_object() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{id}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(limits)?)?;
    std::fs::rename(&tmp, dir.join(format!("{id}.json")))?;
    Ok(())
}

fn theme_cmd(home: &Home, cmd: ThemeCmd, json: bool) -> Result<()> {
    use agentdeck_core::theme as th;
    match cmd {
        ThemeCmd::List => {
            let cfg = home.load()?;
            let current = if cfg.settings.theme == "default" {
                "midnight".to_string()
            } else {
                cfg.settings.theme.clone()
            };
            let list = th::list(&home.dir);
            out(
                json,
                json!(list
                    .iter()
                    .map(|(n, b)| json!({ "name": n, "builtin": b, "active": *n == current }))
                    .collect::<Vec<_>>()),
                || {
                    list.iter()
                        .map(|(n, b)| {
                            format!(
                                "{} {n}{}",
                                if *n == current { "●" } else { " " },
                                if *b { "  (built-in)" } else { "" }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            );
        }
        ThemeCmd::Use { name } => {
            th::load(&home.dir, &name)?;
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            cfg.settings.theme = name.clone();
            home.save(&cfg)?;
            ok(
                json,
                if cfg.settings.theme_auto {
                    format!(
                        "theme '{name}' saved, but the window is following Windows light or dark: it shows once you `agentdeck set settings theme_auto=false`"
                    )
                } else {
                    format!("theme '{name}' in use")
                },
            );
        }
        ThemeCmd::New { name, from } => {
            if th::file_path(&home.dir, &name).exists() {
                bail!("theme '{name}' already exists");
            }
            let mut t = th::load(&home.dir, &from)?;
            t.name = name.clone();
            let p = th::save(&home.dir, &t)?;
            ok(json, format!("created {}", p.display()));
        }
        ThemeCmd::Set { tokens, theme } => {
            let cfg = home.load()?;
            let name = theme.unwrap_or(cfg.settings.theme.clone());
            let name = if name == "default" {
                "midnight".to_string()
            } else {
                name
            };
            if th::is_builtin(&name) && !th::file_path(&home.dir, &name).exists() {
                bail!("'{name}' is built-in and read-only; make your own copy first: agentdeck theme new my-theme --from {name}");
            }
            let t = th::load(&home.dir, &name)?;
            let ops: Vec<Op> = tokens.iter().map(|c| parse_op(c)).collect::<Result<_>>()?;
            let mut new: th::Theme = agentdeck_core::edit::apply(&t, &ops)?;
            new.name = name.clone();
            th::save(&home.dir, &new)?;
            ok(json, format!("theme '{name}' updated"));
        }
        ThemeCmd::Show { name } => {
            let cfg = home.load()?;
            let name = name.unwrap_or(cfg.settings.theme);
            let t = th::load(&home.dir, &name)?;
            out(json, serde_json::to_value(&t)?, || {
                toml::to_string_pretty(&t).unwrap_or_default()
            });
        }
    }
    Ok(())
}

fn ago(secs: u64) -> String {
    match secs {
        0..=119 => "now".into(),
        120..=7199 => format!("{}m ago", secs / 60),
        7200..=172_799 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// The console a command runs in (set by AgentDeck in every console it hosts).
fn this_console() -> Result<String> {
    std::env::var("AGENTDECK_CONSOLE")
        .ok()
        .filter(|s| !s.is_empty())
        .context("give a console (space/pane); this one is not inside AgentDeck")
}

fn browser_cmd(home: &Home, json: bool, c: BrowserCmd) -> Result<ExitCode> {
    use agentdeck_core::cdp;
    // a console AgentDeck started keeps to its own space's tabs
    let page = |id: &str| -> Result<cdp::Page> {
        let b = cdp::find(&home.dir, id)?;
        cdp::tab_allowed(&b)?;
        cdp::Page::of(&b)
    };
    let pretty = |v: &serde_json::Value| serde_json::to_string_pretty(v).unwrap_or_default();
    match c {
        BrowserCmd::List => {
            let l: Vec<_> = cdp::browsers(&home.dir)
                .into_iter()
                .filter(|b| cdp::tab_allowed(b).is_ok())
                .collect();
            out(json, serde_json::to_value(&l)?, || {
                if l.is_empty() {
                    return "no browsers".into();
                }
                l.iter()
                    .map(|b| {
                        format!(
                            "{:<24} {:<9} 127.0.0.1:{:<6} {}",
                            b.id,
                            b.kind,
                            b.port,
                            b.url.clone().unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        BrowserCmd::Open {
            url,
            space,
            show,
            keep,
        } => {
            let b = match space {
                Some(space) => {
                    if !agentdeck_core::live::app_running() {
                        bail!("tabs open in the AgentDeck window: open it first (or leave out --space for a headless browser)");
                    }
                    if let Some(own) = cdp::own_space().filter(|o| *o != space) {
                        bail!("this console is in the space '{own}': open tabs there");
                    }
                    let id = if keep {
                        cdp::free_tab_id(&home.dir, &space)
                    } else {
                        cdp::free_tab_id_as(&home.dir, &space, "view")
                    };
                    home.push_request(&agentdeck_core::store::Request::BrowserOpen {
                        space,
                        url: url.unwrap_or_default(),
                        id: Some(id.clone()),
                        show,
                    })?;
                    cdp::wait_for_tab(&home.dir, &id, 20)?
                }
                None => cdp::open_headless(&home.dir, url.as_deref())?,
            };
            out(json, serde_json::to_value(&b)?, || {
                if b.port == 0 {
                    // a tab on Linux: a page to look at, not to drive
                    format!("{} ({})", b.id, b.kind)
                } else {
                    format!("{} ({}), DevTools at 127.0.0.1:{}", b.id, b.kind, b.port)
                }
            });
        }
        BrowserCmd::Go { id, url } => {
            page(&id)?.navigate(&cdp::address_of(&url))?;
            ok(json, format!("{id}: at {url}"));
        }
        BrowserCmd::Back { id } => {
            page(&id)?.history(true)?;
            ok(json, format!("{id}: back"));
        }
        BrowserCmd::Forward { id } => {
            page(&id)?.history(false)?;
            ok(json, format!("{id}: forward"));
        }
        BrowserCmd::Read { id } => {
            let t = page(&id)?.text()?;
            out(json, json!({ "id": id, "text": t }), || t.clone());
        }
        BrowserCmd::Elements { id } => {
            let v = page(&id)?.elements()?;
            out(json, v.clone(), || pretty(&v));
        }
        BrowserCmd::Click { id, what } => {
            let name = page(&id)?.click(&what)?;
            ok(json, format!("{id}: clicked {name}"));
        }
        BrowserCmd::Type {
            id,
            what,
            text,
            clear,
            submit,
        } => {
            let name = page(&id)?.type_into(&what, &text, clear, submit)?;
            ok(json, format!("{id}: typed into {name}"));
        }
        BrowserCmd::Press { id, key } => {
            page(&id)?.press(&key)?;
            ok(json, format!("{id}: pressed {key}"));
        }
        BrowserCmd::Scroll { id, by, to } => {
            page(&id)?.scroll(by, to.as_deref())?;
            ok(json, format!("{id}: scrolled"));
        }
        BrowserCmd::Wait { id, what, timeout } => {
            page(&id)?.wait_for(&what, timeout)?;
            ok(json, format!("{id}: {what} is there"));
        }
        BrowserCmd::Eval { id, js } => {
            let v = page(&id)?.eval(&js)?;
            out(json, json!({ "id": id, "value": v }), || pretty(&v));
        }
        BrowserCmd::Shot { id, file, full } => {
            page(&id)?.screenshot(&file, full)?;
            ok(json, format!("{id}: picture in {}", file.display()));
        }
        BrowserCmd::Log { id, clear } => {
            let v = page(&id)?.log(clear)?;
            out(json, v.clone(), || {
                v.as_array()
                    .map(|a| {
                        a.iter()
                            .map(|m| {
                                format!(
                                    "{:<5} {}",
                                    m["level"].as_str().unwrap_or(""),
                                    m["text"].as_str().unwrap_or("")
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default()
            });
        }
        BrowserCmd::Network { id, clear } => {
            let v = page(&id)?.network(clear)?;
            out(json, v.clone(), || pretty(&v));
        }
        BrowserCmd::Cdp { id, method, params } => {
            let params: serde_json::Value = match params {
                Some(p) => serde_json::from_str(&p).context("params must be JSON")?,
                None => json!({}),
            };
            let v = page(&id)?.call(&method, params)?;
            out(json, v.clone(), || pretty(&v));
        }
        BrowserCmd::Devtools { id } => {
            let b = cdp::find(&home.dir, &id)?;
            cdp::tab_allowed(&b)?;
            let v = json!({
                "id": id,
                "devtools": format!("http://127.0.0.1:{}", b.port),
                "pages": cdp::targets(b.port)?,
            });
            out(json, v, || {
                format!(
                    "http://127.0.0.1:{} (Playwright: chromium.connectOverCDP; Chrome DevTools MCP: --browserUrl)",
                    b.port
                )
            });
        }
        BrowserCmd::Close { id } => {
            let b = cdp::find(&home.dir, &id)?;
            cdp::tab_allowed(&b)?;
            if b.kind == cdp::BrowserKind::Tab {
                home.push_request(&agentdeck_core::store::Request::BrowserClose {
                    id: id.clone(),
                })?;
            } else {
                cdp::close_headless(&home.dir, &id)?;
            }
            ok(json, format!("{id} closed"));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn console_cmd(home: &Home, json: bool, c: ConsoleCmd) -> Result<ExitCode> {
    use agentdeck_core::console;
    match c {
        ConsoleCmd::List => {
            let l = console::list(&home.dir);
            out(json, serde_json::to_value(&l)?, || {
                if l.is_empty() {
                    return "no consoles running inside AgentDeck".into();
                }
                l.iter()
                    .map(|c| {
                        let state = match c.exit {
                            Some(code) => format!("ended ({code})"),
                            None if c.quiet_ms >= 2000 => {
                                format!("quiet {}s", c.quiet_ms / 1000)
                            }
                            None => "printing".into(),
                        };
                        format!("{:<32} {state}", c.target)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        ConsoleCmd::Start { target, prompt } => {
            let cfg = home.load()?;
            console::start_pane(home, &cfg, &target, &agentdeck_core::util::current_exe()?)?;
            if let Some(p) = prompt {
                // let the agent come up and settle before typing
                let w = console::wait(
                    &home.dir,
                    &target,
                    std::time::Duration::from_secs(3),
                    std::time::Duration::from_secs(90),
                )?;
                if let console::Waited::Exited(code) = w {
                    bail!("{target} ended ({code}) before it was ready");
                }
                console::send(&home.dir, &target, &p, true)?;
            }
            ok(json, format!("started {target}"));
        }
        ConsoleCmd::Attach { target } => {
            let code = attach::run(&home.dir, &target)?;
            if code != 0 {
                return Ok(ExitCode::from(code as u8));
            }
        }
        ConsoleCmd::Read { target, lines } => {
            let target = match target {
                Some(t) => t,
                None => this_console()?,
            };
            let text = console::read(&home.dir, &target, lines)?;
            out(json, json!({ "target": target, "output": text }), || {
                text.trim_end().to_string()
            });
        }
        ConsoleCmd::Send {
            target,
            text,
            no_enter,
            keys,
        } => {
            let text = match text.as_deref() {
                Some("-") => {
                    let mut t = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut t)?;
                    t
                }
                Some(t) => t.to_string(),
                None => String::new(),
            };
            let mut seq = String::new();
            for k in &keys {
                seq.push_str(console::key(k).with_context(|| format!("unknown key {k:?}"))?);
            }
            console::send(&home.dir, &target, &text, !no_enter && keys.is_empty())?;
            if !seq.is_empty() {
                if !text.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                }
                console::input(&home.dir, &target, &seq)?;
            }
            ok(json, format!("sent to {target}"));
        }
        ConsoleCmd::Wait {
            target,
            quiet,
            timeout,
            lines,
        } => {
            let q = util::parse_duration(&quiet).map_err(anyhow::Error::msg)?;
            let t = util::parse_duration(&timeout).map_err(anyhow::Error::msg)?;
            let w = console::wait(&home.dir, &target, q, t)?;
            let text = if lines > 0 {
                Some(console::read(&home.dir, &target, lines)?)
            } else {
                None
            };
            let (word, code) = match &w {
                console::Waited::Quiet => ("quiet".to_string(), ExitCode::SUCCESS),
                console::Waited::Exited(c) => (format!("ended ({c})"), ExitCode::SUCCESS),
                console::Waited::TimedOut => ("timed out".to_string(), ExitCode::from(2)),
            };
            out(
                json,
                json!({ "target": target, "result": w, "output": text }),
                || match &text {
                    Some(t) => format!("{target}: {word}\n{}", t.trim_end()),
                    None => format!("{target}: {word}"),
                },
            );
            return Ok(code);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Close the consoles of a space (their programs hold its folder open).
fn close_space_consoles(home: &Home, cfg: &Config, id: &str) {
    if let Some(s) = cfg.space(id) {
        for p in &s.panes {
            let _ = agentdeck_core::console::close(&home.dir, &format!("{id}/{}", p.id));
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(400));
}

/// A QR code as text: two modules per character, so it stays square in a terminal.
fn qr_text(url: &str) -> String {
    use agentdeck_core::phone;
    let Some(m) = phone::qr(url) else {
        return String::new();
    };
    let dark = |x: isize, y: isize| {
        x >= 0 && y >= 0 && m.get(y as usize).and_then(|r| r.get(x as usize)) == Some(&true)
    };
    let n = m.len() as isize;
    let mut s = String::new();
    // a light border of two modules around it, drawn with inverted blocks
    for y in (-2..n + 2).step_by(2) {
        for x in -2..n + 2 {
            s.push(match (dark(x, y), dark(x, y + 1)) {
                (true, true) => ' ',
                (true, false) => '▄',
                (false, true) => '▀',
                (false, false) => '█',
            });
        }
        s.push('\n');
    }
    s
}

fn phone_cmd(home: &Home, json: bool, c: PhoneCmd) -> Result<ExitCode> {
    use agentdeck_core::phone;
    match c {
        PhoneCmd::Pair => {
            let cfg = home.load()?;
            let np = phone::new_pairing(&home.dir)?;
            let code = np.code;
            // the 6 digits, for the Home Screen copy of the page (it can't scan a QR code)
            let short = format!("{} {}", &np.short[..3], &np.short[3..]);
            let https = phone::https_name(&home.dir);
            let urls = phone::pairing_urls(&cfg.settings.phone, &code, https.as_deref());
            let note = if !cfg.settings.phone.enabled {
                "the phone page is off: turn it on in Settings → Phone, or with \
                 `agentdeck set settings phone.enabled=true`"
            } else if urls.is_empty() {
                "no address to listen on: is Tailscale running, or choose another network \
                 (`agentdeck set settings phone.network=lan`)"
            } else {
                ""
            };
            out(
                json,
                json!({ "code": code, "short_code": short, "urls": urls, "expires_in_seconds": 300, "note": note }),
                || {
                    let mut s = String::new();
                    // one code for both networks: the Wi-Fi address when there is one (an app on
                    // it can use Wi-Fi and Tailscale; one on Tailscale's HTTPS address never Wi-Fi)
                    let pick = urls
                        .iter()
                        .find(|u| !(u.contains(".ts.net") || u.contains("//100.")))
                        .or(urls.first());
                    if let Some(u) = pick {
                        s += &format!("{u}\n{}\n", qr_text(u));
                    }
                    if urls.len() > 1 {
                        s +=
                            "One code for Wi-Fi and Tailscale: the phone uses whichever answers.\n";
                    }
                    if !note.is_empty() {
                        s += &format!("Note: {note}\n");
                    }
                    s += &format!("Or type this code on the phone: {short}\n");
                    s += "Scan it with the phone's camera. It works once, for five minutes.";
                    s
                },
            );
        }
        PhoneCmd::List => {
            let v = phone::list(&home.dir);
            out(json, serde_json::to_value(&v)?, || {
                if v.is_empty() {
                    return "No phones are paired.".into();
                }
                v.iter()
                    .map(|p| format!("{}  {}", p.id, p.name))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        PhoneCmd::Status => {
            let cfg = home.load()?;
            let p = &cfg.settings.phone;
            let addrs: Vec<std::net::SocketAddr> = phone::addresses(p)
                .into_iter()
                .map(|ip| std::net::SocketAddr::new(ip, p.port))
                .collect();
            let up: Vec<String> = addrs
                .iter()
                .filter(|a| {
                    std::net::TcpStream::connect_timeout(a, std::time::Duration::from_millis(400))
                        .is_ok()
                })
                .map(|a| a.to_string())
                .collect();
            let v = json!({ "enabled": p.enabled, "addresses": addrs.iter().map(|a| a.to_string()).collect::<Vec<_>>(), "answering": up });
            out(json, v, || match (p.enabled, up.is_empty()) {
                (false, _) => "the phone page is off".into(),
                (true, true) => {
                    "the phone page is on but doesn't answer (agentdeck phone restart)".into()
                }
                (true, false) => format!("answering at {}", up.join(", ")),
            });
        }
        PhoneCmd::Restart => {
            agentdeck_core::console::phone_restart(&home.dir).context(
                "the console host couldn't restart it (an older host: the window's Settings > Phone > Restart the page serves it from the window)",
            )?;
            ok(
                json,
                "asked the console host to start the phone page again".into(),
            );
        }
        PhoneCmd::Revoke { id } => {
            if !phone::revoke(&home.dir, &id) {
                bail!("no paired phone with the id {id}");
            }
            ok(json, format!("revoked {id}"));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn task_cmd(home: &Home, json: bool, c: TaskCmd) -> Result<ExitCode> {
    use agentdeck_core::task;
    match c {
        TaskCmd::Repos { space } => {
            let cfg = home.load()?;
            let s = cfg
                .space(&space)
                .with_context(|| format!("no space '{space}'"))?;
            let found = agentdeck_core::repos::find(s);
            out(
                json,
                json!(found
                    .iter()
                    .map(|r| json!({ "name": r.name, "path": r.path }))
                    .collect::<Vec<_>>()),
                || {
                    if found.is_empty() {
                        "none (agentdeck task init <space> makes one)".to_string()
                    } else {
                        found
                            .iter()
                            .map(|r| format!("{}  {}", r.name, r.path.display()))
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                },
            );
        }
        TaskCmd::Init { space } => {
            let cfg = home.load()?;
            let s = cfg
                .space(&space)
                .with_context(|| format!("no space '{space}'"))?;
            let dir = task::init_folder(s).with_context(|| {
                format!("{space} has no project folder (not your home folder): set one first")
            })?;
            task::init_repo(&dir)?;
            println!("made a git repository in {}", dir.display());
        }
        TaskCmd::List { space } => {
            let cfg = home.load()?;
            let rows: Vec<serde_json::Value> = cfg
                .spaces
                .iter()
                .filter(|s| s.task.is_some())
                .filter(|s| space.as_deref().is_none_or(|p| s.parent() == Some(p)))
                .map(|s| {
                    let t = s.task.as_ref().unwrap();
                    let ch = task::changes(s).unwrap_or_default();
                    json!({ "id": s.id, "parent": t.parent, "branch": t.branch, "base": t.base,
                        "folder": s.folder, "files": ch.files, "added": ch.added, "removed": ch.removed })
                })
                .collect();
            out(json, json!(rows), || {
                if rows.is_empty() {
                    return "no tasks".into();
                }
                rows.iter()
                    .map(|r| {
                        format!(
                            "{:<28} {:<24} +{} -{}  ({} files)",
                            r["id"].as_str().unwrap_or(""),
                            r["branch"].as_str().unwrap_or(""),
                            r["added"],
                            r["removed"],
                            r["files"]
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        TaskCmd::New {
            space,
            name,
            from,
            agent,
            shell,
            prompt,
            no_start,
            account,
            repo,
        } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            let starter = match agent {
                StarterArg::Claude => task::Starter::Claude,
                StarterArg::Codex => task::Starter::Codex,
                StarterArg::Shell => task::Starter::Shell,
            };
            let id = task::create(
                &mut cfg,
                &task::NewTask {
                    parent: &space,
                    name: &name,
                    from: from.as_deref().unwrap_or(""),
                    starter,
                    shell,
                    account: account.as_deref(),
                    repo: repo.as_deref(),
                },
            )?;
            home.save(&cfg)?;
            drop(_lock);
            let s = cfg.space(&id).cloned().context("the task vanished")?;
            if !no_start {
                let exe = agentdeck_core::util::current_exe()?;
                for p in &s.panes {
                    agentdeck_core::console::start_pane(
                        home,
                        &cfg,
                        &format!("{id}/{}", p.id),
                        &exe,
                    )?;
                }
                if let (Some(p), Some(first)) = (prompt, s.panes.iter().find(|p| p.agent.is_some()))
                {
                    let t = format!("{id}/{}", first.id);
                    let w = agentdeck_core::console::wait(
                        &home.dir,
                        &t,
                        std::time::Duration::from_secs(3),
                        std::time::Duration::from_secs(90),
                    )?;
                    if let agentdeck_core::console::Waited::Exited(code) = w {
                        bail!("{t} ended ({code}) before it was ready");
                    }
                    agentdeck_core::console::send(&home.dir, &t, &p, true)?;
                }
            }
            let t = s.task.as_ref().unwrap();
            out(
                json,
                json!({ "ok": true, "id": id, "branch": t.branch, "folder": s.folder }),
                || {
                    format!(
                        "task {id}: branch {} in {}",
                        t.branch,
                        s.folder.clone().unwrap_or_default()
                    )
                },
            );
        }
        TaskCmd::Merge { task: id } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            close_space_consoles(home, &cfg, &id);
            let msg = task::merge(&mut cfg, &id)?;
            home.save(&cfg)?;
            ok(json, msg);
        }
        TaskCmd::Pr { task: id } => {
            let cfg = home.load()?;
            let msg = task::push_and_pr(&cfg, &id)?;
            ok(json, msg);
        }
        TaskCmd::Discard { task: id, yes } => {
            let _lock = home.lock()?;
            let mut cfg = home.load()?;
            if !yes {
                match task::discard_loses(&cfg, &id) {
                    Ok((dirty, commits)) => bail!(
                        "this throws away {dirty} changed file(s) and {commits} commit(s) not merged: add --yes"
                    ),
                    Err(e) => bail!("{e:#}: add --yes to delete it anyway"),
                }
            }
            close_space_consoles(home, &cfg, &id);
            let msg = task::discard(&mut cfg, &id)?;
            home.save(&cfg)?;
            ok(json, msg);
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_agents_about_their_space() {
        let cfg: Config = toml::from_str(&format!(
            r#"
            [[spaces]]
            id = "shop"
            name = "Shop"
            folder = '{}'
            [[spaces.panes]]
            id = "claude"
            kind = "agent"
            agent = {{ kind = "claude" }}
            [[spaces.panes]]
            id = "api"
            kind = "server"
            command = ["npm", "start"]
            "#,
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let s = cfg.space("shop").unwrap();
        let note = space_note(
            s,
            "claude",
            std::path::Path::new(r"C:\Program Files\AgentDeck\agentdeck.exe"),
        );
        assert!(note.starts_with(NOTE_START), "{note}");
        assert!(note.contains("shop/api (server, runs npm start)"), "{note}");
        // its folder is this repo: named, with the tools for it
        assert!(
            note.contains("Its git repositories: ") && note.contains("list_repos"),
            "{note}"
        );
        assert!(!note.contains("shop/claude ("), "{note}");
        // the browser: there, and how to open it in this space
        assert!(
            note.contains("browser_open (with space shop it opens as a tab"),
            "{note}"
        );
        assert!(
            note.contains(r"agentdeck (the program C:\Program Files\AgentDeck\agentdeck.exe) console start SPACE/PANE"),
            "{note}"
        );
        // safe through cmd.exe: one line, none of its special characters
        assert!(
            !note.contains(['"', '&', '<', '>', '|', '^', '%', '\n']),
            "{note}"
        );
        // already set up for Claude: in the account's .claude.json, for all or this folder
        let d = std::env::temp_dir().join(format!("agentdeck-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!claude_has_agentdeck(Some(&d), Some(&d)));
        let here = d.to_string_lossy().replace('\\', "/");
        std::fs::write(
            d.join(".claude.json"),
            serde_json::to_vec(
                &json!({ "projects": { here: { "mcpServers": { "agentdeck": {} } } } }),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(claude_has_agentdeck(Some(&d), Some(&d)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn statusline_saves_limits() {
        let dir = std::env::temp_dir().join(format!("agentdeck-limits-{}", std::process::id()));
        let input = r#"{"session_id":"abc-123","rate_limits":{"five_hour":{"used_percentage":30,"resets_at":5}}}"#;
        save_claude_limits(&dir, input.as_bytes(), Some("space-1/claude")).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("abc-123.json")).unwrap()).unwrap();
        assert_eq!(saved["five_hour"]["used_percentage"], 30);
        let id = std::fs::read_to_string(dir.join("console~space-1~claude.txt")).unwrap();
        assert_eq!(id, "abc-123");
        // a session id that isn't one, or no limits: nothing written
        let bad = r#"{"session_id":"../x","rate_limits":{}}"#;
        save_claude_limits(&dir, bad.as_bytes(), Some("space-1/claude")).unwrap();
        save_claude_limits(&dir, r#"{"session_id":"def"}"#.as_bytes(), None).unwrap();
        assert!(!dir.join("def.json").exists());
        // a console name that isn't one: no file
        save_claude_limits(&dir, input.as_bytes(), Some("../../x")).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
