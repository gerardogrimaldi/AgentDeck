//! AgentDeck window (milestone 2): spaces sidebar, pane cards with live status,
//! start/stop, autostart toggles, Ctrl+K command palette, live reload of the config.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts_ui;
mod app_state;
mod artwork;
mod attention;
mod bottom_bar;
mod browser_ui;
mod chrome;
mod claude_color;
mod codex_usage;
mod config_ops;
mod console_state;
mod console_text;
mod dialogs;
mod discover_panel;
#[cfg(windows)]
mod drag_ghost;
mod drop_import;
mod editor;
mod git_accounts;
mod git_ui;
mod glass;
mod help;
mod host;
mod kit;
mod layout_engine;
mod lifecycle;
#[cfg(all(target_os = "linux", feature = "browser"))]
mod linux_web;
mod logos;
mod machines_ui;
mod monitor;
mod notify;
mod osc_notify;
mod palette;
mod phone_revive;
mod pick;
mod repos_ui;
mod settings;
mod setup_ui;
mod shortcuts;
mod sidebar;
mod single;
mod space_view;
mod split;
mod switcher;
mod sysstats;
mod tasks;
mod tasks_ui;
mod terminal;
mod theme;
mod theme_editor;
mod tools_panel;
mod top_bar;
#[cfg(target_os = "linux")]
mod tray_linux;
mod update_ui;
mod updater;
mod usage;
// GNU builds only: with MSVC the bindings link the loader in (WebView2LoaderStatic.lib)
#[cfg(all(windows, target_env = "gnu", feature = "browser"))]
mod webview2_loader;
mod whats_new;
#[cfg(target_os = "linux")]
mod x11_hotkey;

use agentdeck_core::launch;
use agentdeck_core::live::{Live, PaneLive, State};
use agentdeck_core::*;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// Keeping a Claude pane's color and its session's `/color` the same.
#[derive(Default)]
struct ColorSync {
    /// Colors the session file reported so far (see `claude_color::Watch::changes`).
    changes: u64,
    /// The pane's color as last seen.
    pane_seen: Option<String>,
    /// `/color` to type into Claude, and when it was typed (Enter follows a moment later).
    pending: Option<String>,
    typed_at: Option<Instant>,
    entered: bool,
    /// When this run's sync began (to give up on a session that can't be found).
    started: Option<Instant>,
}

/// Choices in a tab's right-click menu.
#[derive(Clone, Copy, PartialEq)]
enum TabMenu {
    Find,
    Save,
    Restart,
    CloseOthers,
    Rename,
    BroadcastAll,
    BroadcastToggle,
    BroadcastStop,
    PopOut,
    PhoneMute,
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // programs installed since this process's parent started (before any thread)
    agentdeck_core::setup::refresh_path();
    // the background process that keeps consoles running (no window)
    if args.iter().any(|a| a == "--host") {
        if let Ok(home) = Home::locate() {
            if let Err(e) = host::serve(&home.dir) {
                agentdeck_core::log::write(&home.dir, "host", &format!("error: {e:#}"));
            }
        }
        return Ok(());
    }
    // One window per config folder: a second launch hands over its request and focuses the first.
    let arg_value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let _instance = match Home::locate() {
        Ok(home) => {
            claude_color::set_limits_dir(home.claude_limits_dir());
            // right after an update restart the old window may still be closing
            let wait = if args.iter().any(|a| a == "--after-update") {
                std::time::Duration::from_secs(15)
            } else {
                std::time::Duration::ZERO
            };
            match single::acquire(&home.dir, wait) {
                Some(g) => Some(g),
                None => {
                    if let Some(t) = arg_value("--start") {
                        let _ = home.push_request(&store::Request::Start {
                            target: t,
                            autostart_only: args.iter().any(|a| a == "--autostart-only"),
                        });
                    }
                    if let Some(t) = arg_value("--edit") {
                        let _ = home.push_request(&store::Request::Show { target: t });
                    }
                    single::focus_existing();
                    return Ok(());
                }
            }
        }
        Err(_) => None,
    };
    // AgentDeck's Windows identity, so the taskbar and the top of a notification show its
    // current icon (see `agentdeck_core::identity`). Only for the installed copy, never a
    // build run from its own folder. The first run of a new version stamps the shortcuts
    // first (a second or two); the window takes the identity only once they carry it.
    if !agentdeck_core::packaged::is_packaged() {
        if let (Ok(home), Ok(dir)) = (Home::locate(), agentdeck_core::update::install_dir()) {
            if agentdeck_core::update::is_installed(&dir) {
                if agentdeck_core::update::refresh_icons_once(&home.dir) {
                    agentdeck_core::update::refresh_shortcut_icons(&dir, &home.dir);
                }
                if agentdeck_core::identity::is_ready(&home.dir) {
                    agentdeck_core::identity::set_process_identity();
                }
            }
        }
    }
    // A see-through window has to be requested before it opens.
    let initial_theme = Home::locate().ok().and_then(|h| {
        let cfg = h.load().ok()?;
        agentdeck_core::theme::load(h.shared_dir(), &cfg.settings.theme).ok()
    });
    let see_through = initial_theme.is_some_and(|t| t.window.opacity < 0.999);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("AgentDeck")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([640.0, 400.0])
            .with_transparent(see_through)
            .with_decorations(false)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon-256.png"))
                    .unwrap_or_default(),
            ),
        ..Default::default()
    };
    // web tabs on Linux are GTK pages inside an X11 window (XWayland on a Wayland desktop)
    #[cfg(all(target_os = "linux", feature = "browser"))]
    let options = {
        let mut options = options;
        if linux_web::init() {
            options.event_loop_builder = Some(Box::new(|b| {
                use winit::platform::x11::EventLoopBuilderExtX11;
                b.with_x11();
            }));
        }
        options
    };
    eframe::run_native(
        "AgentDeck",
        options,
        Box::new(|cc| {
            #[cfg(all(target_os = "linux", feature = "browser"))]
            linux_web::keep_errors_apart(cc);
            Ok(Box::new(App::new(&cc.egui_ctx)))
        }),
    )
}

/// Narrower than this (in points), the sidebar folds to the strip by itself.
const NARROW_WINDOW: f32 = 1100.0;

pub struct App {
    engine: layout_engine::Engine,
    home: Option<Home>,
    cfg: Config,
    load_error: Option<String>,
    config_mtime: Option<SystemTime>,
    last_file_check: Instant,

    live: Option<Live>,
    running: BTreeMap<String, PaneLive>,
    last_scan: Instant,
    /// The background scan's latest snapshot, when it changed (taken by `scan`).
    scanned: std::sync::Arc<std::sync::Mutex<Option<BTreeMap<String, PaneLive>>>>,
    /// The running set last written to state.json (written only when it changes).
    running_saved: Vec<String>,
    /// Ready patterns of panes (`startup.ready.output`), made into regexes once each.
    ready_re: std::cell::RefCell<std::collections::HashMap<String, Option<regex::Regex>>>,
    /// The console host's list of consoles, asked for every 2 seconds off the window's thread
    /// (a host that is slow to answer could hold a frame for up to 10 seconds).
    host_listed: std::sync::Arc<std::sync::Mutex<Vec<agentdeck_core::console::Listed>>>,

    selected: Option<String>,
    search: String,
    palette: palette::Palette,
    message: Option<(String, bool, Instant)>,
    cli: Option<PathBuf>,
    editor: Option<editor::Editor>,
    /// Terminals inside the window, by "space/pane".
    sessions: BTreeMap<String, terminal::Session>,
    /// Which tab each space shows: None = overview (cards), Some(target) = a terminal.
    tabs: std::collections::HashMap<String, Option<String>>,
    /// Embedded panes asked to stop with Ctrl+C: force-kill after this time.
    pending_kills: Vec<(String, Instant)>,
    /// Agents asked to stop get a second Ctrl+C at this time: Claude Code takes the first one
    /// as "stop the reply" or "clear the line" and quits on the second.
    pending_nudges: Vec<(String, Instant)>,
    /// Targets whose `ready.output` already matched.
    ready_marked: HashSet<String>,
    /// Running connection panes whose connection is down (their supervisor reconnects).
    link_down: HashSet<String>,
    /// Tabs whose console another terminal has taken (`console attach`), and since when.
    elsewhere: std::collections::HashMap<String, Instant>,
    /// Consoles restarted a moment ago (they say so until something shows).
    restarting: std::collections::HashMap<String, Instant>,
    /// Consoles you stopped: their end is not an error.
    stopped_by_you: HashSet<String>,
    last_ready_check: Instant,
    /// `--start <target>` from the command line, run after autostart.
    start_arg: Option<(String, bool)>,
    /// Sidebar collapsed to a slim strip (remembered in state/ui.json).
    sidebar_slim: bool,
    /// The window is too narrow for the sidebar beside the content: it folds to the strip.
    narrow: bool,
    /// Folded that way, the sidebar is open over the content; it holds where you were when it
    /// opened, so going somewhere else closes it.
    sidebar_peek: Option<String>,
    /// The update card was closed for this update state (see `update_key`).
    update_dismissed: Option<String>,
    /// Space being dragged in the sidebar to reorder it.
    drag_space: Option<String>,
    /// Pane card being dragged ("space/pane").
    drag_pane: Option<String>,
    /// Tab being dragged in the top bar ("space/pane").
    drag_tab: Option<String>,
    /// The drag started on a split's bar: the console's size, and where it was grabbed.
    split_grab: Option<(Vec2, Vec2)>,
    /// Claude Code panes: their session file, followed for `/color`; and the sync state.
    claude_watch: std::collections::HashMap<String, claude_color::Watch>,
    /// When each console the host runs really started (a reopened window attaches later).
    console_started: std::collections::HashMap<String, SystemTime>,
    /// Codex panes: their session file, followed for tokens and plan use.
    codex_watch: std::collections::HashMap<String, codex_usage::Watch>,
    color_sync: std::collections::HashMap<String, ColorSync>,
    /// Per space: consoles that get what's typed into any of them (broadcast).
    broadcast: std::collections::HashMap<String, HashSet<String>>,
    /// A tab let go over the console area this frame: the space view splits with it.
    split_drop: Option<String>,
    /// Split view of each space: consoles shown together (see split.rs).
    splits: std::collections::HashMap<String, split::Layout>,
    /// The sizes of consoles that were resized in a split.
    split_sizes: split::Sizes,
    /// Spaces whose split shows only the console in front, for the moment.
    split_zoom: HashSet<String>,
    /// Consoles asking for a look ("space/pane" → why), until they are seen.
    attention: std::collections::HashMap<String, String>,
    /// Agent consoles busy printing since this time (finished = quiet again).
    agent_busy: std::collections::HashMap<String, Instant>,
    /// The phone page's "a phone used the internet address" note last seen (its time), and
    /// when it was last looked at.
    public_seen: (u64, Option<Instant>),
    /// Agents that ring the bell when done: printing since this time (how long a reply took).
    bell_busy: std::collections::HashMap<String, Instant>,
    /// When an agent console was last reported as waiting (its own clock): it isn't again
    /// until something is typed into it.
    agent_notified: std::collections::HashMap<String, u64>,
    /// Consoles whose end was already reported; ready markers already reported.
    exit_seen: HashSet<String>,
    ready_seen: HashSet<String>,
    /// Supervised consoles whose error ("exited with N. Press Enter…") was reported.
    crash_seen: HashSet<String>,
    /// The report kept of each console's last stop with an error.
    reports: HashMap<String, std::path::PathBuf>,
    /// Consoles just picked up again (after a restart, or taken over from the host): until
    /// then, an end found on their screen was there before (its replay), not news.
    quiet_until: BTreeMap<String, Instant>,
    /// Browser tabs (web pages beside the consoles).
    web: browser_ui::Browsers,
    last_crash_scan: Instant,
    /// The main window (taskbar flash, notifications).
    hwnd: isize,
    tray: notify::Tray,
    /// Files dropped on the window, waiting for "Add" in the import dialog.
    drop_offer: Option<drop_import::Offer>,
    /// Closing (or restarting for an update) with "keep them running": leave the
    /// background consoles running.
    keep_consoles: bool,
    /// Temporary consoles (a shell opened in a pane's folder): they live in this window only,
    /// are never saved or restored, and end with their tab or with the program.
    temp_consoles: BTreeMap<String, std::path::PathBuf>,
    /// The agents "+" offers, and when they were looked for.
    agents_here: Option<(Instant, Vec<agentdeck_core::setup::NewAgent>)>,
    ai_accounts: accounts_ui::AccountsBox,
    /// Running agents whose account was just changed, waiting for how to restart them.
    account_switch: Vec<accounts_ui::Switch>,
    /// The environment each console was started with: the login it really runs on, whatever
    /// the config says by now.
    started_env: std::collections::HashMap<String, std::collections::BTreeMap<String, String>>,
    /// The tabs closed by hand, the latest last (to reopen them).
    closed_tabs: Vec<lifecycle::ClosedTab>,
    /// Ended consoles whose tab stays, to show why: they ended while the window was closed,
    /// or had failed when they were stopped.
    ended_kept: HashSet<String>,
    temp_seq: u32,
    /// When the host was last asked for consoles started elsewhere (the command line).
    adopt_at: Instant,
    /// The board (agents in columns by state) is shown instead of the space, and whether it lists
    /// only agents or every console.
    board_open: bool,
    board_agents_only: bool,
    /// How a space's panes are shown (cards or a board); remembered.
    panes_view: PanesView,
    /// The "user@host" typed in the "+" menu for a quick SSH pane.
    quick_ssh: String,
    /// The repos of the space in front, found in the background; and the section folded or not.
    repos: repos_ui::ReposUi,
    /// The Git view of the space in front (View: Git).
    git: git_ui::GitView,
    /// "Ask several agents": the prompt and which agent consoles get it.
    ask: Option<AskDraft>,
    /// A space with no git repository, waiting for the yes of "create one?" (space id, name).
    init_repo_ask: Option<(String, String)>,
    /// The agent "own copy" was clicked on, for the New task dialog about to open.
    task_agent: Option<agentdeck_core::setup::NewAgent>,
    /// The form last drawn in the side panel: another one starts at its top.
    editor_shown: Option<(std::mem::Discriminant<editor::Editor>, usize)>,
    /// A pane waiting for the yes of "Delete pane…" (space, pane).
    delete_pane: Option<(String, String)>,
    /// A script Ctrl+clicked in a console, waiting in its box (run / editor / folder), and the
    /// box's "don't ask again for this folder".
    script_ask: Option<std::path::PathBuf>,
    script_trust: bool,
    /// A picture Ctrl+clicked in a console, waiting in its box (tab / app / folder), the space it
    /// was clicked in, and the box's "always do this".
    picture_ask: Option<(std::path::PathBuf, String)>,
    picture_always: bool,
    /// Consoles shown in a window of their own (not in their tab).
    popped: HashSet<String>,
    /// Where a console dragged out of the window opens its own (screen position, points).
    popped_at: std::collections::HashMap<String, egui::Pos2>,
    /// The titles of web tabs' own windows (how each is found to move its page in).
    web_titles: std::collections::HashMap<String, String>,
    /// Frames a pop-out has been put back in place (it settles in its first few).
    popped_frames: std::collections::HashMap<String, u8>,
    /// Where a browser tab was dragged to in its space's tab bar: in front of this console
    /// (temporary tabs aren't in the config, so their place is kept here).
    web_anchor: std::collections::HashMap<String, String>,
    /// Where the pointer was last seen while a tab is dragged (let go outside the window, the
    /// pointer can be reported gone in the same frame).
    drag_ptr: Option<egui::Pos2>,
    /// Which account each space (or pane) runs as, and the repo-owner note: read from files and
    /// git, so kept for a while (key "space/pane" or "space/").
    acct_cache: std::collections::HashMap<
        String,
        (Instant, Option<(agentdeck_core::accounts::Label, bool)>),
    >,
    /// The "other account's repo" note per space: found by git on a background thread (it runs
    /// a program), never while the window draws.
    mismatch: RepoNotes,
    mismatch_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Tasks (git worktrees): the New task dialog, confirmations, changed lines.
    tasks: tasks_ui::TaskUi,
    /// Agents at work (a spinner on their tab) or done with what they were asked (a check),
    /// and since when each one has been printing.
    work: std::collections::HashMap<String, Work>,
    /// This PC's load and each console's, for the bottom bar.
    sysstats: sysstats::SysStats,
    monitor: monitor::Monitor,
    /// The Spending card (from the bottom bar's cost) is open.
    /// The meter is rolling to its next value: what it showed, and since when.
    meter_roll: Option<(String, Instant)>,
    /// The cost chip is rolling to its other value: what it showed, and since when.
    chip_roll: Option<(String, Instant)>,
    work_since: std::collections::HashMap<String, Instant>,
    /// Spaces whose tasks are folded away in the sidebar (state/ui.json).
    tasks_hidden: HashSet<String>,
    /// Consoles open last time that died with the PC (a reboot): opened again on start.
    reopen: Vec<String>,
    /// The open consoles last written to state/last_run.json.
    open_saved: Vec<String>,
    /// `stopped_by_you` as last written to state/stopped.json.
    stopped_saved: HashSet<String>,
    /// The Claude session of each pane (state/claude_sessions.json), to resume after a reboot.
    claude_ids: std::collections::BTreeMap<String, String>,
    /// Start these panes resuming this session (once), and the session each one resumed.
    resume_next: std::collections::HashMap<String, String>,
    resumed: std::collections::HashMap<String, String>,
    /// When this window opened: a console that started before it (kept by the background host
    /// over an update) is in the session saved for it in `claude_ids`.
    opened: SystemTime,
    /// Quit was picked in the tray menu: close even with "close to tray".
    quitting: bool,
    /// The tray (and its hidden window) exists; the hotkey last registered.
    tray_ready: bool,
    /// The space switcher (hotkey), how the window was before it, spaces by recent use.
    switcher: switcher::Switcher,
    tools: tools_panel::ToolsPanel,
    agent_setup: setup_ui::AgentSetup,
    machines: machines_ui::Machines,
    /// The set-up card has opened by itself once (kept in ui.json).
    agent_setup_seen: bool,
    switcher_before: Option<notify::Before>,
    recent_spaces: Vec<String>,
    hotkey_applied: Option<String>,
    hotkey_checked: bool,
    /// The "still running in the tray" notification was shown this session.
    told_tray: bool,
    /// Asking whether to keep the consoles running through an update restart.
    restart_dialog: bool,
    /// The "Software update" panel (what's new).
    whats_new: whats_new::WhatsNew,
    /// The manual (F1).
    pub help: help::Help,
    /// Where the pointer grabbed the dragged item, from its top.
    drag_off: f32,
    /// How far below the dragged tab's top edge it was grabbed.
    drag_off_y: f32,
    /// The dragged tab's picture, following the pointer past the window's edge too.
    #[cfg(windows)]
    drag_ghost: drag_ghost::DragGhost,
    /// Last measured height of each pane card, for the drag layout.
    card_h: std::collections::HashMap<String, f32>,
    updater: updater::Updater,
    /// Width the sidebar had last frame (the top bar lines up with it).
    sidebar_w: f32,
    /// The tab strip last frame (the mouse wheel over it scrolls the tabs sideways), and a
    /// scroll position to jump to (a hidden-tabs count was clicked).
    tab_strip: Option<egui::Rect>,
    tab_scroll_to: Option<f32>,
    /// The (space, tab) in front last frame: a new one is scrolled into view.
    tab_shown: Option<(String, String)>,
    /// How wide the tab strip could be: when it changes, the tab in front is shown again.
    tabs_room: f32,
    /// Font size of a console made bigger or smaller with Ctrl+=/−/wheel (this run only).
    font_zoom: std::collections::HashMap<String, f32>,
    /// What consoles wanted lately, newest first (target, name, what, when), for the inbox.
    history: std::collections::VecDeque<(String, String, String, Instant)>,
    /// Renaming a tab (its pane): target, the name typed, put the keyboard in the field.
    renaming: Option<(String, String, bool)>,
    /// When a console was first seen ended (for state/last_run.json).
    ended_at: std::collections::HashMap<String, Instant>,
    /// Tabs closed with × while running: removed once their program has ended.
    close_when_done: HashSet<String>,
    corners_done: bool,
    /// The window's place, kept in state/ui.json so it opens where it was: the last normal
    /// (not maximized) rectangle in physical pixels, whether it was maximized, and when it last
    /// changed (it is written a second after the last change).
    win_rect: Option<[i32; 4]>,
    win_max: bool,
    win_changed: Option<Instant>,
    win_restored: bool,
    /// What was in front last time (state/ui.json "view"): the space, each space's tab and the
    /// splits. Put back as the consoles come back, until you click or type, or 30 seconds pass.
    view_restore: Option<serde_json::Value>,
    view_applied: std::collections::HashSet<String>,
    /// The view as last written (or, while restoring, as read).
    view_saved: serde_json::Value,
    view_started: Instant,
    /// Diagnostics dialog (agentdeck doctor) when open.
    doctor: Option<Vec<agentdeck_core::doctor::Check>>,

    settings: settings::SettingsWindow,
    /// When to run app-level autostart (after settings.startup.startup_delay).
    pending_autostart: Option<Instant>,
    /// Autostarted spaces that have a `startup.delay` of their own, with when it is over.
    delayed_spaces: Vec<(Instant, String)>,
    /// What was running last time (read before the first scan overwrites it).
    restore_targets: Vec<String>,
    close_dialog: bool,
    allow_close: bool,

    ctx: egui::Context,
    theme: agentdeck_core::theme::Theme,
    theme_mtime: Option<SystemTime>,
    /// Windows' app mode as last seen: Some(true) light, Some(false) dark, None not known yet.
    system_light: Option<bool>,
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        let (home, err) = match Home::locate() {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let mut app = App {
            engine: Default::default(),
            home,
            cfg: Config::default(),
            load_error: err,
            config_mtime: None,
            last_file_check: Instant::now()
                .checked_sub(Duration::from_secs(10))
                .unwrap_or_else(std::time::Instant::now),
            live: Live::new().ok(),
            running: BTreeMap::new(),
            last_scan: Instant::now()
                .checked_sub(Duration::from_secs(10))
                .unwrap_or_else(std::time::Instant::now),
            scanned: Default::default(),
            running_saved: Vec::new(),
            ready_re: Default::default(),
            host_listed: Default::default(),
            selected: None,
            search: String::new(),
            palette: palette::Palette::default(),
            message: None,
            cli: launch::cli_exe(),
            editor: None,
            sessions: BTreeMap::new(),
            tabs: std::collections::HashMap::new(),
            pending_kills: Vec::new(),
            pending_nudges: Vec::new(),
            ready_marked: HashSet::new(),
            link_down: HashSet::new(),
            elsewhere: Default::default(),
            restarting: Default::default(),
            stopped_by_you: Default::default(),
            last_ready_check: Instant::now(),
            start_arg: None,
            sidebar_slim: false,
            narrow: false,
            sidebar_peek: None,
            update_dismissed: None,
            drag_space: None,
            drag_pane: None,
            drag_tab: None,
            split_grab: None,
            broadcast: Default::default(),
            claude_watch: Default::default(),
            console_started: Default::default(),
            codex_watch: Default::default(),
            color_sync: Default::default(),
            split_drop: None,
            splits: Default::default(),
            split_sizes: Default::default(),
            split_zoom: Default::default(),
            attention: Default::default(),
            agent_busy: Default::default(),
            bell_busy: Default::default(),
            public_seen: (0, None),
            agent_notified: Default::default(),
            exit_seen: HashSet::new(),
            ready_seen: HashSet::new(),
            crash_seen: HashSet::new(),
            reports: Default::default(),
            quiet_until: BTreeMap::new(),
            web: browser_ui::Browsers::new(None),
            last_crash_scan: Instant::now(),
            hwnd: 0,
            tray: notify::Tray::default(),
            drop_offer: None,
            keep_consoles: false,
            temp_consoles: BTreeMap::new(),
            agents_here: None,
            ai_accounts: Default::default(),
            account_switch: Vec::new(),
            started_env: Default::default(),
            closed_tabs: Vec::new(),
            ended_kept: HashSet::new(),
            temp_seq: 0,
            adopt_at: Instant::now(),
            board_open: false,
            board_agents_only: true,
            panes_view: PanesView::Cards,
            git: Default::default(),
            quick_ssh: String::new(),
            repos: Default::default(),
            ask: None,
            delete_pane: None,
            script_ask: None,
            script_trust: false,
            picture_ask: None,
            picture_always: false,
            init_repo_ask: None,
            task_agent: None,
            editor_shown: None,
            popped: Default::default(),
            popped_at: Default::default(),
            web_titles: Default::default(),
            popped_frames: Default::default(),
            web_anchor: Default::default(),
            drag_ptr: None,
            acct_cache: Default::default(),
            mismatch: Default::default(),
            mismatch_busy: Default::default(),
            tasks: Default::default(),
            tasks_hidden: HashSet::new(),
            work: Default::default(),
            sysstats: Default::default(),
            monitor: Default::default(),
            meter_roll: None,
            chip_roll: None,
            work_since: Default::default(),
            reopen: Vec::new(),
            open_saved: Vec::new(),
            stopped_saved: HashSet::new(),
            claude_ids: Default::default(),
            resume_next: Default::default(),
            resumed: Default::default(),
            opened: SystemTime::now(),
            quitting: false,
            tray_ready: false,
            switcher: Default::default(),
            tools: Default::default(),
            agent_setup: Default::default(),
            agent_setup_seen: false,
            switcher_before: None,
            recent_spaces: Vec::new(),
            hotkey_applied: None,
            hotkey_checked: true,
            told_tray: false,
            restart_dialog: false,
            whats_new: Default::default(),
            help: Default::default(),
            drag_off: 0.0,
            drag_off_y: 0.0,
            #[cfg(windows)]
            drag_ghost: Default::default(),
            card_h: Default::default(),
            updater: updater::Updater::new(),
            sidebar_w: 260.0,
            tab_strip: None,
            tab_scroll_to: None,
            tab_shown: None,
            tabs_room: 0.0,
            font_zoom: Default::default(),
            renaming: None,
            history: Default::default(),
            ended_at: Default::default(),
            close_when_done: HashSet::new(),
            corners_done: false,
            win_rect: None,
            win_max: false,
            win_changed: None,
            win_restored: false,
            view_restore: None,
            view_applied: Default::default(),
            view_saved: serde_json::Value::Null,
            view_started: Instant::now(),
            doctor: None,
            machines: Default::default(),
            settings: settings::SettingsWindow::default(),
            pending_autostart: None,
            delayed_spaces: Vec::new(),
            restore_targets: Vec::new(),
            close_dialog: false,
            allow_close: false,
            ctx: ctx.clone(),
            theme: agentdeck_core::theme::Theme::default(),
            theme_mtime: None,
            system_light: None,
        };
        if let Some(h) = &app.home {
            if let Err(e) = h.ensure() {
                app.load_error = Some(format!("{e:#}"));
            }
        }
        app.reload();
        // the light or dark theme from the first frame (eframe knows the system mode already)
        app.system_light = app.ctx.system_theme().map(|t| t == egui::Theme::Light);
        app.load_theme();
        // updates: remove copies left by a previous update, then check (at most once a day)
        let store = agentdeck_core::packaged::is_packaged();
        if !store {
            if let Ok(dir) = agentdeck_core::update::install_dir() {
                agentdeck_core::update::cleanup_old(&dir);
            }
            app.updater.watch(ctx);
        }
        if let (false, Some(h)) = (store, &app.home) {
            let up = &app.cfg.settings.updates;
            if up.check_on_start && agentdeck_core::update::due(&h.dir) {
                agentdeck_core::update::mark_checked(&h.dir);
                app.updater.check(ctx, up.auto_install);
            }
        }
        if let Some(h) = &app.home {
            phone_revive::watch(&h.dir);
        }
        // what the window remembers (state/ui.json), read once
        let ui_saved: serde_json::Value = app
            .home
            .as_ref()
            .and_then(|h| std::fs::read_to_string(h.dir.join("state").join("ui.json")).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        // first start of a new version: show what's new in it (not on a fresh install)
        let seen = Some(&ui_saved).and_then(|v| v["seen_version"].as_str().map(String::from));
        // someone who used an earlier version (a fresh install has no state yet): a version
        // seen before, or what ran last time (state.json sits in the config folder itself)
        let had_state = seen.is_some()
            || app
                .home
                .as_ref()
                .is_some_and(|h| h.dir.join("state.json").exists());
        if seen.as_deref() != Some(agentdeck_core::update::CURRENT) {
            app.whats_new.open = had_state && !whats_new::NOTES.trim().is_empty();
        }
        notify::set_paused(
            Some(&ui_saved)
                .and_then(|v| v["notifications_paused"].as_bool())
                .unwrap_or(false),
        );
        app.tools.limit = ui_saved["tools_height"].as_f64().map(|h| h as f32);
        app.sidebar_slim = Some(&ui_saved)
            .and_then(|v| v["sidebar_slim"].as_bool())
            .unwrap_or(false);
        app.panes_view = match Some(&ui_saved)
            .and_then(|v| v["panes_view"].as_str().map(String::from))
            .as_deref()
        {
            Some("board") => PanesView::Board,
            Some("git") => PanesView::Git,
            _ => PanesView::Cards,
        };
        if let Some(t) = Some(&ui_saved).and_then(|v| v["git_tab"].as_str().map(String::from)) {
            app.git.set_tab(&t);
        }
        if let Some(l) = Some(&ui_saved).and_then(|v| v["git_lanes"].as_str().map(String::from)) {
            app.git.set_lanes(&l);
        }
        if let Some(v) = Some(&ui_saved).and_then(|v| v["git_split"].as_bool()) {
            app.git.set_split(v);
        }
        if let Ok(v) = serde_json::from_value(ui_saved["git_shares"].clone()) {
            app.git.set_shares(v);
        }
        if let Ok((c, l)) =
            serde_json::from_value::<(usize, usize)>(ui_saved["console_size"].clone())
        {
            terminal::set_last_size(c, l);
        }
        app.tasks_hidden = Some(&ui_saved)
            .and_then(|v| serde_json::from_value(v["tasks_hidden"].clone()).ok())
            .unwrap_or_default();
        if let Some(h) = &app.home {
            app.restore_targets = h.load_running();
        }
        // browser tabs open again where they were
        let scan_ctx = app.ctx.clone();
        app.start_scanner(&scan_ctx);
        app.web = browser_ui::Browsers::new(app.home.as_ref().map(|h| h.dir.clone()));
        // the pane names new tabs must not take
        app.config_changed();
        let saved_web: Vec<serde_json::Value> = Some(&ui_saved)
            .and_then(|v| serde_json::from_value(v["web_tabs"].clone()).ok())
            .unwrap_or_default();
        for w in saved_web {
            let (Some(space), Some(url)) = (w["space"].as_str(), w["url"].as_str()) else {
                continue;
            };
            // its pane was deleted while the window was closed: the tab goes with it
            let deleted = w["pane"] == true
                && w["id"]
                    .as_str()
                    .is_some_and(|t| app.cfg.pane_at(t).is_none());
            if app.cfg.space(space).is_some() && !deleted {
                let id = app.web.open(space, url, w["id"].as_str());
                // tabs from before browser panes: they become panes
                app.ensure_web_pane(&id);
            }
        }
        let st = app.cfg.settings.startup.clone();
        let delay = util::parse_duration(&st.startup_delay).unwrap_or_default();
        app.pending_autostart = Some(Instant::now() + delay);
        if let Ok(exe) = agentdeck_core::util::current_exe() {
            if let Err(e) = autostart::sync_launch_with_windows(st.launch_with_windows, &exe) {
                app.note(format!("launch at login: {e:#}"), true);
            }
        }
        app.offer_account_names();
        // consoles still running in the background host (after an update restart): pick them up
        if let Some(h) = app.home.clone() {
            for c in host::list(&h.dir) {
                match terminal::Session::hosted(ctx, &h.dir, &c.target, None) {
                    Ok(mut sess) => {
                        sess.want_focus = false;
                        app.sessions.insert(c.target.clone(), sess);
                        // one that had ended before the restart: its tab comes back to show
                        // why, but its end was before, not news now (no "needs you" again)
                        if c.exit.is_some() {
                            app.exit_seen.insert(c.target.clone());
                            app.crash_seen.insert(c.target.clone());
                            app.ended_kept.insert(c.target.clone());
                        }
                        app.quiet_until
                            .insert(c.target.clone(), Instant::now() + QUIET_AFTER_PICKUP);
                    }
                    Err(e) => app.note(format!("{}: {e:#}", c.target), true),
                }
            }
            if !app.sessions.is_empty() {
                app.note(
                    format!(
                        "{} console(s) still running, back in their tabs",
                        app.sessions.len()
                    ),
                    false,
                );
            }
            // the last run didn't end by closing (the PC restarted, or it was closed keeping
            // the consoles) and its consoles are gone: open them again once started
            let last = read_state(&h.dir, "last_run.json");
            let open: Vec<String> =
                serde_json::from_value(last["consoles"].clone()).unwrap_or_default();
            if !last["clean"].as_bool().unwrap_or(true) && app.sessions.is_empty() {
                app.reopen = open.clone();
            }
            // consoles outlive the window: what login each one is on does too
            app.started_env = serde_json::from_value(read_state(&h.dir, "console_logins.json"))
                .unwrap_or_default();
            app.claude_ids = serde_json::from_value(read_state(&h.dir, "claude_sessions.json"))
                .unwrap_or_default();
            // the ended ones the person had stopped themselves still say so, not "an error"
            app.stopped_saved =
                serde_json::from_value(read_state(&h.dir, "stopped.json")).unwrap_or_default();
            app.stopped_by_you = app.stopped_saved.clone();
            app.stopped_by_you.retain(|t| app.ended_kept.contains(t));
            write_state(
                &h.dir,
                "last_run.json",
                &serde_json::json!({ "clean": false, "consoles": open }),
            );
            app.open_saved = open;
        }
        // `--edit <space>[/<pane>]` / `--edit new` / `--edit profiles`: open an editor right away.
        let args: Vec<String> = std::env::args().collect();
        if let Some(t) = args
            .iter()
            .position(|a| a == "--edit")
            .and_then(|i| args.get(i + 1))
        {
            app.open_editor_for(t);
        }
        if let Some(t) = args
            .iter()
            .position(|a| a == "--start")
            .and_then(|i| args.get(i + 1))
        {
            app.start_arg = Some((t.clone(), args.iter().any(|a| a == "--autostart-only")));
        }
        app.agent_setup_seen = ui_saved["agent_setup_seen"].as_bool().unwrap_or(false);
        // a PC with no agent yet: offer to install one, once
        let none = agentdeck_core::setup::ALL
            .iter()
            .filter(|a| **a != agentdeck_core::setup::Setup::Ollama)
            .all(|a| a.installed().is_none());
        if args.iter().any(|a| a == "--agent-setup") || (none && !app.agent_setup_seen) {
            app.agent_setup_seen = true;
            app.agent_setup.show_card();
            app.whats_new.open = false;
        }
        // `--board`: start on the board
        if args.iter().any(|a| a == "--board") {
            app.board_open = true;
        }
        // `--manual [topic]`: open the manual (at that section)
        if let Some(i) = args.iter().position(|a| a == "--manual") {
            let topic = args.get(i + 1).filter(|t| !t.starts_with("--"));
            app.help.open_at(topic.map(String::as_str).unwrap_or(""));
            // asked for the manual: just that (what's new waits for the next start)
            app.whats_new.open = false;
        }
        let from_login = std::env::args().any(|a| a == "--startup");
        if from_login && st.start_minimized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        app
    }

    /// The session a Claude pane had last (followed by its watch, or saved before), when the
    /// pane has no fixed `resume` and the session's file still exists.
    fn last_claude_session(&self, space: &str, pane: &str) -> Option<String> {
        let a = self.cfg.space(space)?.pane(pane)?.agent.as_ref()?;
        if a.resume.is_some() || !matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude) {
            return None;
        }
        let id = self.claude_ids.get(&format!("{space}/{pane}"))?;
        // only a conversation the pane's account has: another account can't resume it
        let spec = launch::resolve(&self.cfg, space, pane).ok()?;
        let dir = agentdeck_core::accounts::folder_used(
            agentdeck_core::accounts::Agent::Claude,
            &spec.env,
        );
        agentdeck_core::accounts::conversation_in(&dir, id).map(|_| id.clone())
    }

    // ------------------------------------------------------------ data

    fn note(&mut self, msg: impl Into<String>, error: bool) {
        let msg = msg.into();
        if let Some(h) = &self.home {
            agentdeck_core::log::write(&h.dir, if error { "window error" } else { "window" }, &msg);
        }
        self.message = Some((msg, error, Instant::now()));
    }

    pub fn open_editor_for(&mut self, t: &str) {
        match t {
            "new" => self.new_space(),
            "theme" => self.open_theme_editor(),
            "discover" => self.open_discover(),
            "doctor" => self.run_doctor(),
            "setup" => self.agent_setup.show_card(),
            "machines" => self.open_machines(),
            "board" => self.board_open = true,
            "ask" => self.open_ask(),
            "settings" => {
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
            }
            "profiles" => {
                self.editor = Some(editor::Editor::Profiles(editor::ProfilesDraft::new(
                    &self.cfg,
                )))
            }
            _ => {
                let (sid, pid) = t
                    .split_once('/')
                    .map(|(a, b)| (a, Some(b)))
                    .unwrap_or((t, None));
                if let Some(space) = self.cfg.space(sid).cloned() {
                    self.selected = Some(space.id.clone());
                    self.editor = Some(match pid.and_then(|p| space.pane(p)) {
                        Some(p) => {
                            editor::Editor::Pane(Box::new(editor::PaneDraft::edit(&space, p)))
                        }
                        None if pid == Some("new") => {
                            editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(&space)))
                        }
                        None => editor::Editor::Space(Box::new(editor::SpaceDraft::edit(&space))),
                    });
                }
            }
        }
    }

    pub fn open_discover(&mut self) {
        self.editor = Some(editor::Editor::Discover(Box::new(
            discover_panel::DiscoverDraft::new(&self.cfg, self.selected.as_deref()),
        )));
    }

    pub fn open_theme_editor(&mut self) {
        if let Some(h) = &self.home {
            self.editor = Some(editor::Editor::Theme(Box::new(
                theme_editor::ThemeDraft::new(h.dir.clone(), &self.theme).with_modes(
                    self.cfg.settings.theme_auto,
                    self.cfg.settings.theme_dark.clone(),
                    self.cfg.settings.theme_light.clone(),
                ),
            )));
        }
    }

    pub fn new_space(&mut self) {
        self.editor = Some(editor::Editor::Space(Box::new(
            editor::SpaceDraft::new_space(&self.cfg),
        )));
    }

    pub fn open_folder(&mut self) {
        if let Some(h) = &self.home {
            let _ = agentdeck_core::util::open_path(&h.dir);
        }
    }

    /// The folder a pane works in on this PC (None for a remote pane or when it is missing).
    fn pane_folder(&mut self, space: &str, pane: &str) -> Option<std::path::PathBuf> {
        match launch::resolve(&self.cfg, space, pane) {
            Ok(spec) if spec.cwd.is_dir() => Some(spec.cwd),
            Ok(spec) => {
                self.note(
                    format!("folder {} does not exist", spec.cwd.display()),
                    true,
                );
                None
            }
            Err(e) => {
                self.note(format!("{space}/{pane}: {e:#}"), true);
                None
            }
        }
    }

    /// Open a pane's folder (Explorer, Finder, the Linux file manager).
    fn open_pane_folder(&mut self, space: &str, pane: &str) {
        if let Some(dir) = self.pane_folder(space, pane) {
            if let Err(e) = agentdeck_core::util::open_path(&dir) {
                self.note(e.to_string(), true);
            }
        }
    }

    /// A temporary shell in a pane's folder, as a tab of its space. It runs in this window
    /// (not the background host), is not saved to the config, and ends when its tab is
    /// closed with the x or when the program closes.
    fn open_temp_console(&mut self, space: &str, pane: &str) {
        let Some(dir) = self.pane_folder(space, pane) else {
            return;
        };
        self.temp_seq += 1;
        let tgt = format!("{space}/tmp-{}", self.temp_seq);
        if self.spawn_temp(&tgt, dir) {
            self.tabs.insert(space.to_string(), Some(tgt));
        }
    }

    /// + > Temporary terminal: one in the space's folder (the user's own when it has none).
    fn open_space_terminal(&mut self, space: &str) {
        let Some(s) = self.cfg.space(space) else {
            return;
        };
        let dir = agentdeck_core::repos::pane_dir(s, &Pane::default())
            .unwrap_or_else(|| agentdeck_core::util::expand("~").into());
        if !dir.is_dir() {
            self.note(format!("folder {} does not exist", dir.display()), true);
            return;
        }
        self.temp_seq += 1;
        let tgt = format!("{space}/tmp-{}", self.temp_seq);
        if self.spawn_temp(&tgt, dir) {
            self.tabs.insert(space.to_string(), Some(tgt));
        }
    }

    /// Run the shell of a temporary console (`space/tmp-N`, not in the config) in `dir`.
    fn spawn_temp(&mut self, tgt: &str, dir: std::path::PathBuf) -> bool {
        let mut argv = launch::shell_argv(&self.cfg.settings.default_shell);
        let program = std::path::PathBuf::from(argv.remove(0));
        // the space's account and git identity, as in its panes
        let space = tgt.split('/').next().unwrap_or_default();
        let env = match launch::space_env(&self.cfg, space, tgt) {
            Ok(e) => e.into_iter().collect(),
            Err(e) => {
                self.note(format!("could not open a terminal: {e:#}"), true);
                return false;
            }
        };
        match terminal::Session::spawn(&self.ctx, tgt, &program, &argv, &dir, env) {
            Ok(sess) => {
                self.sessions.insert(tgt.to_string(), sess);
                self.temp_consoles.insert(tgt.to_string(), dir);
                true
            }
            Err(e) => {
                self.note(format!("could not open a terminal: {e:#}"), true);
                false
            }
        }
    }

    pub fn select(&mut self, space: &str) {
        self.selected = Some(space.to_string());
    }

    /// Show a space, focusing the console its tab shows (keyboard moves between spaces).
    fn go_to_space(&mut self, sid: &str) {
        self.select(sid);
        if let Some(Some(t)) = self.tabs.get(sid).cloned() {
            if let Some(s) = self.sessions.get_mut(&t) {
                s.want_focus = true;
            }
        }
    }

    /// Move `step` spaces along the sidebar, wrapping around.
    fn cycle_space(&mut self, step: i32) {
        let n = self.cfg.spaces.len() as i32;
        if n == 0 {
            return;
        }
        let at = self
            .selected
            .as_ref()
            .and_then(|s| self.cfg.spaces.iter().position(|x| &x.id == s))
            .map(|i| i as i32)
            .unwrap_or(if step > 0 { -1 } else { 0 });
        let id = self.cfg.spaces[((at + step).rem_euclid(n)) as usize]
            .id
            .clone();
        self.go_to_space(&id);
    }

    /// Scale a console's font by `f` (0 = back to its own size), for this run.
    fn zoom_console(&mut self, t: &str, f: f32) {
        if f == 0.0 {
            self.font_zoom.remove(t);
        } else {
            let z = self.font_zoom.get(t).copied().unwrap_or(1.0) * f;
            self.font_zoom.insert(t.to_string(), z.clamp(0.5, 3.0));
        }
    }

    /// Consoles shown right now: the selected space's tab, and the split it belongs to.
    fn visible_consoles(&self) -> Vec<String> {
        let Some(sid) = &self.selected else {
            return Vec::new();
        };
        let Some(cur) = self.tabs.get(sid).cloned().flatten() else {
            return Vec::new();
        };
        match self.splits.get(sid) {
            Some(l) if split::contains(l, &cur) => l.concat(),
            _ => vec![cur],
        }
    }

    fn state_of(&self, target: &str) -> Option<State> {
        self.running.get(target).map(|l| l.state).or_else(|| {
            (self.temp_consoles.contains_key(target) || self.web.has(target))
                .then_some(State::Running)
        })
    }

    // ------------------------------------------------------------ ui

    fn account_of(&mut self, sid: &str, pane: Option<&str>) -> AccountNote {
        let key = format!("{sid}/{}", pane.unwrap_or(""));
        let fresh = self
            .acct_cache
            .get(&key)
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(20))
            .map(|(_, v)| v.clone());
        let base = match fresh {
            Some(v) => v,
            None => {
                // the label reads a small file; the repo note below is the slow part
                let v = self.cfg.space(sid).map(|space| {
                    let pane_def = pane.and_then(|p| space.pane(p));
                    // ("" on a pane: it asked for this PC's login, worth saying too)
                    let explicit = agentdeck_core::accounts::profile_of(space, pane_def).is_some()
                        || pane_def.is_some_and(|p| p.profile.as_deref() == Some(""));
                    (
                        agentdeck_core::accounts::label(&self.cfg, space, pane_def),
                        explicit,
                    )
                });
                self.acct_cache.insert(key, (Instant::now(), v.clone()));
                v
            }
        };
        let (mut label, mut explicit) = base?;
        // saved but not restarted: don't name the new account as if it were running
        if pane.is_some_and(|p| self.account_pending(&format!("{sid}/{p}"))) {
            if label.profile == "default" {
                label.profile = "This PC's login".to_string();
            }
            label.profile = format!("{} after restart", label.profile);
            label.login = None;
            explicit = true;
        }
        let note = self.repo_owner_note(sid);
        (explicit || note.is_some()).then_some((label, note))
    }

    /// The "this repo belongs to another GitHub account" note of a space, as last found. When it is
    /// older than 20 seconds (or not found yet) it is looked for again on a background thread.
    fn repo_owner_note(&mut self, sid: &str) -> Option<String> {
        let (known, stale) = match self.mismatch.lock() {
            Ok(m) => match m.get(sid) {
                Some((at, v)) => (v.clone(), at.elapsed() >= Duration::from_secs(20)),
                None => (None, true),
            },
            Err(_) => (None, false),
        };
        // only a space that names a GitHub login folder can have one
        let wants = self
            .cfg
            .space(sid)
            .and_then(|s| s.git_identity.as_ref())
            .and_then(|g| g.gh_config.as_deref())
            .is_some_and(|g| !g.trim().is_empty());
        if wants
            && stale
            && !self
                .mismatch_busy
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            if let Some(space) = self.cfg.space(sid).cloned() {
                let (cache, busy, id) = (
                    self.mismatch.clone(),
                    self.mismatch_busy.clone(),
                    sid.to_string(),
                );
                std::thread::spawn(move || {
                    let _reset = repos_ui::ResetOnDrop(busy);
                    let note = agentdeck_core::accounts::owner_mismatch(&space);
                    if let Ok(mut m) = cache.lock() {
                        m.insert(id, (Instant::now(), note));
                    }
                });
            } else {
                self.mismatch_busy
                    .store(false, std::sync::atomic::Ordering::Relaxed);
            }
        }
        known
    }

    fn toggle_sidebar(&mut self) {
        // in a narrow window it opens over the content, and what you keep it as is left alone
        if self.narrow {
            self.sidebar_peek = match self.sidebar_peek {
                Some(_) => None,
                None => Some(self.place()),
            };
            return;
        }
        self.sidebar_slim = !self.sidebar_slim;
        self.save_ui_state();
    }

    /// The strip is what sits beside the content.
    fn rail_shown(&self) -> bool {
        self.sidebar_slim || self.narrow
    }

    /// The space, the tab and the form being looked at, and what is open over them.
    fn place(&self) -> String {
        let tab = self.selected.as_ref().and_then(|s| self.tabs.get(s));
        let over = [
            self.editor.is_some(),
            self.palette.is_open(),
            self.settings.open,
        ];
        format!("{:?} {tab:?} {over:?}", self.selected)
    }

    /// The whole sidebar over the content, beside which there is only the strip. It closes on a
    /// click elsewhere, on Esc, and once you have gone somewhere with it.
    fn sidebar_over(
        &mut self,
        ui: &mut egui::Ui,
        strip: egui::Rect,
        right: bool,
        bottom: i8,
        desktop: bool,
    ) {
        if self
            .sidebar_peek
            .as_ref()
            .is_some_and(|p| *p != self.place())
        {
            self.sidebar_peek = None;
        }
        if self.sidebar_peek.is_none() {
            return;
        }
        let ctx = ui.ctx().clone();
        let window = ctx.content_rect();
        let width = theme::sidebar_width().clamp(220.0, window.width() * 0.8);
        let left = if right {
            window.right() - width
        } else {
            window.left()
        };
        let rect = egui::Rect::from_min_size(
            egui::pos2(left, strip.top()),
            egui::vec2(width, strip.height()),
        );
        egui::Area::new(egui::Id::unique("sidebar-over"))
            // below menus and dialogs, over the content
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .show(&ctx, |ui| {
                // its clicks are its own, between the rows too
                ui.allocate_rect(rect, egui::Sense::click());
                ui.painter().rect_filled(rect, 0.0, theme::chrome());
                ui.painter().vline(
                    if right { rect.left() } else { rect.right() },
                    rect.y_range(),
                    ui.visuals().window_stroke,
                );
                let inner = egui::Rect::from_min_max(
                    rect.min + egui::vec2(theme::m(18.0) as f32, theme::m(9.0) as f32),
                    rect.max - egui::vec2(theme::m(12.0) as f32, f32::from(bottom)),
                );
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                child.set_clip_rect(rect);
                if desktop {
                    self.desktop_sessions(&mut child);
                }
                self.sidebar(&mut child);
            });
        // a menu opened from it reaches past it: a click in that menu isn't one elsewhere
        let away = !egui::Popup::is_any_open(&ctx)
            && ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| p.y >= rect.top() && !rect.contains(p))
            });
        if away {
            self.sidebar_peek = None;
        }
    }

    /// A pane's program is running: its tab is open and its program hasn't ended (an ended one
    /// keeps its tab until Enter, with "exited with…": it isn't counted as running).
    fn program_runs(&self, target: &str) -> bool {
        self.running
            .get(target)
            .is_some_and(|l| l.state == State::Running)
    }

    /// Number of panes running (only ones still in the config).
    fn running_count(&self) -> usize {
        self.running
            .values()
            .filter(|l| l.state == State::Running)
            .filter(|l| self.cfg.pane_at(&l.target).is_some())
            .count()
    }

    pub fn run_doctor(&mut self) {
        if let Some(h) = &self.home {
            let exe_dir = agentdeck_core::util::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|p| p.to_path_buf()));
            self.doctor = Some(agentdeck_core::doctor::run(h, exe_dir.as_deref()));
        }
    }

    pub fn open_logs(&mut self) {
        if let Some(h) = &self.home {
            let dir = agentdeck_core::log::path(&h.dir)
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or(h.dir.clone());
            let _ = std::fs::create_dir_all(&dir);
            let _ = agentdeck_core::util::open_path(&dir);
        }
    }

    /// The New task dialog for a space (a note when its folder isn't a git repo).
    fn open_new_task(&mut self, id: &str) {
        self.open_new_task_for(id, None);
    }

    /// The same, with an agent already picked.
    fn open_new_task_for(&mut self, id: &str, agent: Option<agentdeck_core::setup::NewAgent>) {
        use agentdeck_core::task::Starter;
        self.task_agent = agent;
        let Some(s) = self.cfg.space(id) else { return };
        let s = match s.parent().and_then(|p| self.cfg.space(p)) {
            Some(parent) => parent.clone(), // a task's own menu: a sibling task
            None => s.clone(),
        };
        // no repository at all: offer to make one (after asking)
        if agentdeck_core::repos::find(&s).is_empty() {
            self.init_repo_ask = Some((s.id.clone(), s.display_name().to_string()));
            return;
        }
        match tasks_ui::NewTaskDraft::for_space(&s, &self.cfg) {
            Ok(mut d) => {
                match agent {
                    Some((_, "claude", _)) | None => {}
                    Some((_, "codex", _)) => d.starter = Starter::Codex,
                    Some(a) => (d.starter, d.other) = (Starter::Other(a), Some(a)),
                }
                self.tasks.new = Some(d);
            }
            Err(e) => self.note(e, true),
        }
    }

    /// Bring up a console: its space, its tab, the keyboard in it.
    fn show_console(&mut self, t: &str) {
        let Some((sp, _)) = t.split_once('/') else {
            return;
        };
        let sp = sp.to_string();
        self.select(&sp);
        if self.sessions.contains_key(t) {
            self.tabs.insert(sp, Some(t.to_string()));
            if let Some(s) = self.sessions.get_mut(t) {
                s.want_focus = true;
            }
        }
        self.attention.remove(t);
    }

    /// The repo each console works in, from what was found for the spaces looked at.
    fn repo_lines(&self) -> RepoLines {
        let mut out = RepoLines::new();
        for space in &self.cfg.spaces {
            let Some(r) = self.repos.get(&space.id) else {
                continue;
            };
            let list: Vec<agentdeck_core::repos::Repo> =
                r.repos.iter().map(|(x, _)| x.clone()).collect();
            for pane in &space.panes {
                if let Some(i) = agentdeck_core::repos::repo_of_pane(&list, space, pane) {
                    if let Some(st) = &r.repos[i].1 {
                        out.insert(
                            format!("{}/{}", space.id, pane.id),
                            (r.repos[i].0.name.clone(), st.clone()),
                        );
                    }
                }
            }
        }
        out
    }

    pub fn toggle_board(&mut self) {
        self.board_open = !self.board_open;
    }

    pub fn toggle_panes_view(&mut self) {
        self.panes_view = match self.panes_view {
            PanesView::Cards => PanesView::Board,
            PanesView::Board | PanesView::Git => PanesView::Cards,
        };
        self.save_ui_state();
    }

    fn close_tab(&mut self, t: &str) {
        self.popped.remove(t);
        self.web_titles.remove(t);
        self.web_anchor.remove(t);
        if let Some(s) = self.sessions.remove(t) {
            s.close();
        }
        self.close_when_done.remove(t);
        self.temp_consoles.remove(t);
        self.forget_run(t);
        let sid = t.split('/').next().unwrap_or_default().to_string();
        if let Some(m) = self.broadcast.get_mut(&sid) {
            m.remove(t);
        }
        if self.tabs.get(&sid).cloned().flatten().as_deref() == Some(t) {
            self.tabs.insert(sid, None);
        }
    }
}

/// An agent's tab: at work, or done (since this moment on its console's clock).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Work {
    Busy,
    Done(u64),
}

/// What a task's right-click menu asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TaskAct {
    Code,
    Merge,
    Pr,
    Console,
    Discard,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Inbox {
    NeedsYou,
    Working,
    Quiet,
    Ended,
}

struct InboxItem {
    /// The pane runs an agent (Claude, Codex…), not a plain console or a server.
    agent: bool,
    target: String,
    name: String,
    space: String,
    color: Color32,
    group: Inbox,
    what: String,
    quiet: Duration,
}

/// A JSON file of the state folder (Null when missing or broken).
fn read_state(home: &std::path::Path, name: &str) -> serde_json::Value {
    std::fs::read_to_string(home.join("state").join(name))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::Value::Null)
}

fn write_state(home: &std::path::Path, name: &str, v: &serde_json::Value) {
    let p = home.join("state").join(name);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// Room under the bottom bar (the window's edge), as much as the panels above keep.
fn bar_bottom() -> i8 {
    theme::m(6.0).max(4)
}

/// An agent's reply must take this long for its end to show a Windows notification; shorter
/// ones only badge the tab and flash the taskbar.
/// How long after a console is picked up again (restart, takeover) an end found on its
/// screen counts as old: its output is replayed then.
const QUIET_AFTER_PICKUP: Duration = Duration::from_secs(6);

const AGENT_TOAST_AFTER: Duration = Duration::from_secs(60);

/// The exit code in a supervised console's last "exited with N. Press Enter to close this
/// tab." line, if its screen ends on one.
fn crash_code(sess: &terminal::Session) -> Option<String> {
    // the screen's rows joined (a long line wraps), its last such message
    let tail: String = sess.recent_text(120).lines().map(str::trim_end).collect();
    tail.rfind("exited with ")
        .map(|i| &tail[i + "exited with ".len()..])
        // spaces at a wrap point get trimmed away: compare without them
        .filter(|rest| rest.replace(" ", "").contains("PressEntertoclosethistab"))
        .and_then(|rest| rest.split(['.', ';']).next())
        .map(|c| c.trim().to_string())
}

/// "12s", "4m", "2h".
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// How long the agent meter takes to roll to its next value, in seconds.
const METER_ROLL: f32 = 0.28;

/// One value the agent meter can show.
#[derive(Clone)]
struct MeterItem {
    /// "5h", "week", "context" (as saved in `settings.bar.meter`)
    key: String,
    /// On the meter: "5h", "Week", "Context".
    short: &'static str,
    /// On the card: "5-hour window", "Week", "Context".
    name: &'static str,
    /// 0..1
    share: f32,
    /// "resets in 2h 10m", "110k of 1M tokens"
    detail: String,
}

/// A label only if all of it fits in what is left of the row (a cut word reads wrong).
fn fit_label(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> Option<egui::Response> {
    let text: egui::WidgetText = text.into();
    let g = text.clone().into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    (g.size().x <= ui.available_width()).then(|| ui.label(text))
}

/// `text` cut in the middle ("C:/Users/…/claude.cmd") until `fits` takes it: of a path or a
/// command line, both ends say something.
fn elide_middle(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| {
        let head = keep / 3;
        let mut s: String = chars[..head].iter().collect();
        s.push('…');
        s.extend(&chars[chars.len() - (keep - head)..]);
        s
    };
    // the most characters that fit
    let (mut lo, mut hi) = (0, chars.len().saturating_sub(1));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&cut(mid)) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

/// `text` in `font` on one line of at most `width`, cut in the middle if it has to be.
fn one_line(p: &egui::Painter, text: &str, font: &egui::FontId, width: f32) -> String {
    elide_middle(text, |s| {
        p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
            <= width
    })
}

/// One agent console in the spending list.
struct SpendRow {
    glyph: chrome::Glyph,
    /// "Space › pane"
    name: String,
    model: String,
    tokens: String,
    /// "$0.17", "free", "5h 35% · week 79%", "12k tokens"
    cost: String,
    free: bool,
    /// For the order (dollars).
    sort: f64,
}

fn short_age(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        _ => format!("{}h", s / 3600),
    }
}

/// How the panes of a space are shown: as the cards of the Overview, or as a board.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum PanesView {
    #[default]
    Cards,
    Board,
    /// The space's repository: who it acts as, changed files, diffs, commit, push.
    Git,
}

/// A pane that is not running, for the board's last column.
struct StoppedPane {
    target: String,
    name: String,
    what: String,
    color: Color32,
}

/// For each console target ("space/pane"): the repo it works in and how it stands.
type RepoLines = std::collections::HashMap<String, (String, agentdeck_core::repos::RepoStatus)>;

/// What was clicked on a board.
enum BoardPick {
    /// A console that is open: go to it.
    Open(String),
    /// A pane that is not running: start it.
    Start(String),
}

/// The "Ask several agents" dialog: the prompt, and the agent consoles that can get it.
struct AskDraft {
    prompt: String,
    /// (target "space/pane", label, on)
    rows: Vec<(String, String, bool)>,
    focus: bool,
}

/// The "other account's repo" note of each space, and when it was found.
type RepoNotes =
    std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (Instant, Option<String>)>>>;

/// An account label and the repo-owner note, when a space or pane has either.
type AccountNote = Option<(agentdeck_core::accounts::Label, Option<String>)>;

/// "work · me@example.com"
fn account_text(l: &agentdeck_core::accounts::Label) -> String {
    match &l.login {
        Some(e) => format!("{} · {e}", l.profile),
        None => l.profile.clone(),
    }
}

/// The account a space or pane runs as: a small tag, "work · me@example.com".
fn account_chip(ui: &mut egui::Ui, l: &agentdeck_core::accounts::Label) {
    // plain text, like the folder beside it: a filled box read as a button that isn't one
    let text = RichText::new(account_text(l)).small().color(theme::muted());
    ui.add(egui::Label::new(text).truncate())
        .on_hover_text("The account its agents log in as");
}

/// The name of a console that is not a pane of the config (a temporary terminal).
fn pane_fallback(pid: &str) -> String {
    if pid.starts_with("tmp-") {
        "terminal (temporary)".to_string()
    } else {
        pid.to_string()
    }
}

/// The name of a console tab without a pane in the config: a temporary terminal says so.
fn tab_fallback(t: &str) -> String {
    match t.split_once('/') {
        Some((_, p)) if p.starts_with("tmp-") => pane_fallback(p),
        _ => t.to_string(),
    }
}

fn short(s: &str) -> String {
    if s.chars().count() > 12 {
        format!("{}…", s.chars().take(8).collect::<String>())
    } else {
        s.to_string()
    }
}

/// Development builds: count frames and their repaint causes, logged once a second.
#[cfg(debug_assertions)]
fn dev_repaints(ctx: &egui::Context, home: Option<std::path::PathBuf>) {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static SEEN: RefCell<(Option<std::time::Instant>, u32, HashMap<String, u32>)> =
            RefCell::new((None, 0, HashMap::new()));
    }
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        s.1 += 1;
        for c in ctx.repaint_causes() {
            *s.2.entry(format!("{}:{} {}", c.file, c.line, c.reason))
                .or_default() += 1;
        }
        let start = *s.0.get_or_insert_with(std::time::Instant::now);
        if start.elapsed() >= std::time::Duration::from_secs(1) {
            let mut top: Vec<(String, u32)> = s.2.drain().collect();
            top.sort_by_key(|t| std::cmp::Reverse(t.1));
            top.truncate(6);
            let msg = format!(
                "{} frames/s; asked by: {}",
                s.1,
                top.iter()
                    .map(|(k, n)| format!("{k} x{n}"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            if let Some(h) = &home {
                agentdeck_core::log::write(h, "repaints", &msg);
            }
            s.0 = Some(std::time::Instant::now());
            s.1 = 0;
        }
    });
}

impl eframe::App for App {
    /// The window is going away: end the background consoles too, unless restarting for an
    /// update with "keep them running".
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_ui_state();
        // the consoles open now (ones that just ended count, see save_open)
        self.save_open();
        // temporary consoles end with the program (dropping a window console shuts it down)
        for t in std::mem::take(&mut self.temp_consoles).into_keys() {
            self.sessions.remove(&t);
        }
        if let Some(h) = &self.home {
            // closed keeping the consoles: if they are gone next time (a reboot), they
            // open again
            let open = &self.open_saved;
            write_state(
                &h.dir,
                "last_run.json",
                &serde_json::json!({ "clean": !self.keep_consoles, "consoles": open }),
            );
            if !self.keep_consoles {
                host::shutdown(&h.dir);
            }
        }
    }

    /// Runs before every frame, and also while the window is minimized or hidden (when
    /// `ui` doesn't), so finished agents and crashes are noticed in the background too.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // "Quit AgentDeck" in the tray menu: close as the × does (it may ask first)
        if notify::take_quit() {
            self.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // the hotkey: open the space switcher; pressed again while it shows, put AgentDeck away
        if let Some(before) = notify::take_hotkey() {
            if self.switcher.open {
                self.switcher.open = false; // pressed again: close it
            } else {
                self.switcher.show_it();
                self.switcher_before = Some(before);
            }
        }
        if self.switcher.open {
            // the switcher is drawn by `ui`, which doesn't run while AgentDeck is hidden or
            // minimized unless asked, one frame at a time
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        // spaces by recent use (for the switcher)
        if let Some(sel) = &self.selected {
            if self.recent_spaces.first() != Some(sel) {
                self.recent_spaces.retain(|s| s != sel);
                self.recent_spaces.insert(0, sel.clone());
                self.recent_spaces.truncate(20);
            }
        }
        if let Some((sp, what)) = notify::take_space_action() {
            match what {
                notify::SpaceAction::Open => self.select(&sp),
                notify::SpaceAction::Start => self.start(&sp, false),
                notify::SpaceAction::Stop => self.stop(&sp),
            }
        }
        // the tray menu's spaces and the icon's tooltip, kept current
        let spaces: Vec<(String, String, usize)> = self
            .cfg
            .spaces
            .iter()
            .map(|s| {
                let n = s
                    .panes
                    .iter()
                    .filter(|p| self.program_runs(&format!("{}/{}", s.id, p.id)))
                    .count();
                (s.id.clone(), s.display_name().to_string(), n)
            })
            .collect();
        notify::set_spaces(spaces);
        // the show/hide hotkey, registered again when the setting changes
        if self.tray_ready
            && self.hotkey_applied.as_deref() != Some(self.cfg.settings.hotkey.as_str())
        {
            let hk = self.cfg.settings.hotkey.clone();
            notify::set_hotkey(&hk);
            if !hk.trim().is_empty() && notify::parse_hotkey(&hk).is_none() {
                self.note(
                    format!("hotkey '{hk}' is not a key combination like ctrl+alt+space"),
                    true,
                );
            }
            self.hotkey_applied = Some(hk);
            self.hotkey_checked = false;
        }
        if !self.hotkey_checked && self.hotkey_applied.is_some() {
            // the registration happens on the tray thread: look at the result a moment later
            self.hotkey_checked = true;
            if !notify::hotkey_ok() {
                let hk = self.cfg.settings.hotkey.clone();
                self.note(
                    format!("hotkey {hk} is taken by another program; pick another in Settings"),
                    true,
                );
            }
        }
        let mut tip = format!("AgentDeck · {} running", self.running.len());
        if !self.attention.is_empty() {
            tip += &format!(" · {} waiting for you", self.attention.len());
        }
        if notify::paused() {
            tip += " · notifications paused";
        }
        self.tray.set_tip(&tip);
        if notify::take_settings() {
            let st = self.cfg.settings.clone();
            self.settings.open(&st);
        }
        if notify::take_paused_changed() {
            self.save_ui_state();
            self.note(
                if notify::paused() {
                    "notifications paused (the tray menu turns them back on)"
                } else {
                    "notifications on"
                },
                false,
            );
        }
        // a notification was clicked: show its console (the window is already in front)
        if let Some(t) = notify::take_clicked() {
            if t.is_empty() {
                // the internet-address notification: to Settings (the Phone card is in it)
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
            } else {
                self.show_console(&t);
            }
        }
        self.watch_attention(ctx);
        self.watch_public_phone(ctx);
        self.track_work();
        // first: it learns when the host's consoles really started (the usage readers need it)
        self.adopt_consoles();
        self.sync_claude_colors();
        let done: Vec<(String, bool)> = self
            .tasks
            .results
            .lock()
            .map(|mut v| v.drain(..).collect())
            .unwrap_or_default();
        for (m, err) in done {
            self.tasks.stale();
            self.note(m, err);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.narrow = ui.ctx().content_rect().width() < NARROW_WINDOW;
        if !self.narrow {
            self.sidebar_peek = None;
        }
        if self.drag_tab.is_none() {
            #[cfg(windows)]
            self.drag_ghost.idle(ui.ctx());
            self.split_grab = None;
        }
        self.web.frame_start(ui.ctx(), frame);
        for id in std::mem::take(&mut self.web.opened) {
            if let Some(w) = self.web.tabs.get(&id) {
                self.tabs.insert(w.space.clone(), Some(id.clone()));
            }
            self.ensure_web_pane(&id);
        }
        // a browser tab whose pane is gone (deleted, renamed, its space removed) closes: kept
        // open, it would come back as a pane at the next start
        let orphans: Vec<String> = self
            .web
            .tabs
            .keys()
            .filter(|t| {
                if agentdeck_core::cdp::is_viewer(t) {
                    // a viewer tab has no pane: it closes with its space
                    let sid = t.split('/').next().unwrap_or_default();
                    self.cfg.space(sid).is_none()
                } else {
                    self.cfg.pane_at(t).is_none()
                }
            })
            .cloned()
            .collect();
        for t in orphans {
            self.web.close(&t);
            let sid = t.split('/').next().unwrap_or_default().to_string();
            if self.tabs.get(&sid).cloned().flatten().as_deref() == Some(t.as_str()) {
                self.tabs.insert(sid, None);
            }
        }
        for ask in self.web.take_asks() {
            match ask {
                browser_ui::Ask::External(u) => ui.ctx().open_url(egui::OpenUrl::new_tab(u)),
                // a browser pane keeps the address typed into it as its page
                browser_ui::Ask::Typed(t, url) => {
                    let web_pane = t.split_once('/').and_then(|(s, p)| {
                        self.cfg
                            .space(s)
                            .and_then(|sp| sp.pane(p))
                            .filter(|pn| pn.kind == PaneKind::Web)
                            .map(|_| (s.to_string(), p.to_string()))
                    });
                    if let Some((s, p)) = web_pane {
                        self.edit(|c| {
                            if let Some(pn) = c.space_mut(&s).and_then(|sp| sp.pane_mut(&p)) {
                                pn.url = Some(url.clone());
                            }
                        });
                    }
                }
            }
        }
        // development builds: AGENTDECK_DEV_REPAINTS=1 writes, once a second, how many frames
        // were drawn and what asked for them (file:line), to the log
        #[cfg(debug_assertions)]
        if std::env::var_os("AGENTDECK_DEV_REPAINTS").is_some() {
            dev_repaints(ui.ctx(), self.home.as_ref().map(|h| h.dir.clone()));
        }
        // how long hover cards wait (Settings → Consoles); only touched when it changed
        let delay = self.cfg.settings.hover_delay_ms as f32 / 1000.0;
        if ui.style().interaction.tooltip_delay != delay {
            ui.ctx()
                .all_styles_mut(|s| s.interaction.tooltip_delay = delay);
        }
        if !self.corners_done {
            chrome::round_corners(frame);
            self.hwnd = chrome::hwnd(frame);
            chrome::set_main_window(self.hwnd);
            self.tray.install(ui.ctx(), self.hwnd);
            self.tray_ready = true;
            self.corners_done = true;
        }
        self.remember_window(ui.ctx());
        // the keys of the shortcuts come from the config (Settings → Keyboard shortcuts)
        shortcuts::set(&self.cfg.settings.shortcuts);
        // next / previous tab of this space (Ctrl+Tab and Ctrl+Shift+Tab by default; taken before
        // the consoles see the keys, the one with more keys first)
        let prev = shortcuts::pressed(ui, "prev_tab");
        let next = shortcuts::pressed(ui, "next_tab");
        if next || prev {
            self.cycle_tab(if next { 1 } else { -1 });
        }
        if shortcuts::pressed(ui, "reopen_tab") {
            self.reopen_tab();
        }
        // the manual
        if shortcuts::pressed(ui, "manual") {
            if self.help.open {
                self.help.open = false;
            } else {
                self.help.open_at("");
            }
        }
        // move this tab left / right
        let left = shortcuts::pressed(ui, "move_tab_left");
        let right = shortcuts::pressed(ui, "move_tab_right");
        if left || right {
            self.move_tab(if right { 1 } else { -1 });
            // bring it back into view: the bar only scrolls when another tab is picked
            self.tab_shown = None;
        }
        // this console's font bigger, smaller, back (Ctrl+= / Ctrl+- / Ctrl+0; Ctrl+wheel too)
        if let Some(t) = self
            .selected
            .as_ref()
            .and_then(|s| self.tabs.get(s).cloned().flatten())
        {
            let step = if shortcuts::pressed(ui, "font_bigger") {
                Some(1.1)
            } else if shortcuts::pressed(ui, "font_smaller") {
                Some(1.0 / 1.1)
            } else if shortcuts::pressed(ui, "font_reset") {
                Some(0.0)
            } else {
                None
            };
            if let Some(f) = step {
                self.zoom_console(&t, f);
            }
        }
        // spaces: previous / next, jump to the 1st…9th, back to the previous one
        // (Ctrl+↑/↓, Ctrl+1…9, Ctrl+` by default)
        let jump = shortcuts::jump(ui);
        let up = shortcuts::pressed(ui, "prev_space");
        let down = shortcuts::pressed(ui, "next_space");
        let back = shortcuts::pressed(ui, "last_space");
        if up || down {
            self.cycle_space(if down { 1 } else { -1 });
        }
        if let Some(n) = jump {
            if let Some(s) = self.cfg.spaces.get(n).map(|s| s.id.clone()) {
                self.go_to_space(&s);
            }
        }
        if back {
            if let Some(s) = self.recent_spaces.get(1).cloned() {
                self.go_to_space(&s);
            }
        }
        // files dragged over or dropped on the window: where the mouse is (consoles check it)
        let (hovering, dropping) = ui.input(|i| {
            (
                !i.raw.hovered_files.is_empty(),
                !i.raw.dropped_files.is_empty(),
            )
        });
        let drop_pos = (hovering || dropping)
            .then(|| chrome::cursor_pos(self.hwnd, ui.ctx().pixels_per_point()))
            .flatten();
        ui.ctx().data_mut(|d| {
            match drop_pos {
                Some(p) => {
                    d.insert_temp(chrome::drop_pos_id(), p);
                }
                None => d.remove::<egui::Pos2>(chrome::drop_pos_id()),
            }
            d.remove::<bool>(chrome::drop_taken_id());
            // set again below while consoles are drawn
            d.remove::<egui::Rect>(egui::Id::unique("agentdeck-console-area"));
        });
        chrome::resize_edges(ui.ctx());
        self.watch_file();
        // fonts picked by single panes (registered once; cheap when nothing changed)
        let pane_fonts: Vec<String> = self
            .cfg
            .spaces
            .iter()
            .flat_map(|s| s.panes.iter().filter_map(|p| p.font.clone()))
            .collect();
        let shown = match &self.editor {
            Some(editor::Editor::Theme(d)) => d.draft.clone(),
            _ => self.theme.clone(),
        };
        theme::set_pane_fonts(ui.ctx(), &shown, pane_fonts);
        if self.pending_autostart.is_some_and(|t| Instant::now() >= t) {
            self.pending_autostart = None;
            self.run_autostart();
        }
        self.start_delayed_spaces();
        self.scan(false);
        ui.ctx().request_repaint_after(Duration::from_millis(1000));
        self.handle_close(ui.ctx());
        self.tick_sessions();
        let mut done: Vec<String> = self
            .close_when_done
            .iter()
            .filter(|t| self.sessions.get(*t).is_none_or(|s| s.exited()))
            .cloned()
            .collect();
        // "exited with N. Press Enter to close this tab": Enter was pressed, the console
        // ended, so the tab goes as it said
        done.extend(
            self.sessions
                .iter()
                .filter(|(t, s)| {
                    s.exited() && self.crash_seen.contains(*t) && !self.ended_kept.contains(*t)
                })
                .map(|(t, _)| t.clone()),
        );
        for t in done {
            self.close_tab(&t);
        }
        if self.pending_autostart.is_none() {
            if let Some((t, auto)) = self.start_arg.take() {
                self.start(&t, auto);
            }
        }

        if shortcuts::pressed(ui, "palette") {
            self.palette.toggle();
        }

        if let Some(h) = &self.home {
            self.engine.poll(h.shared_dir());
            if self.engine.enabled() || self.monitor.wanted(&h.dir) {
                self.monitor.tick(&h.dir, &self.cfg);
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
        }
        self.layout_installer(ui.ctx());
        if self.engine.enabled() && self.editor.is_none() {
            let mut overlay = self.engine.overlay(&shown);
            if self.engine.palette.as_ref() != Some(&overlay) {
                theme::apply(ui.ctx(), &overlay);
                self.engine.palette = Some(overlay.clone());
            }
            std::mem::swap(&mut self.theme, &mut overlay);
            let active = self.theme.clone();
            self.layout_view(ui, &active);
            std::mem::swap(&mut self.theme, &mut overlay);
        } else if self.engine.palette.take().is_some() {
            theme::apply(ui.ctx(), &shown);
            ui.ctx().request_repaint();
            self.standard_view(ui, &shown);
        } else {
            self.standard_view(ui, &shown);
        }
        if self.palette.is_open() {
            let actions = palette::actions(&self.cfg, &self.running);
            if let Some(a) = self.palette.show(ui.ctx(), &actions) {
                a.run(self);
            }
        }
        if self.settings.open {
            let out = self.settings.show(ui.ctx());
            match &out {
                settings::Outcome::AiAccounts => {
                    self.settings.open = false;
                    self.ai_accounts.open();
                }
                settings::Outcome::OpenFolder => self.open_folder(),
                settings::Outcome::SetUpAgents => {
                    self.settings.open = false;
                    self.agent_setup.show_card();
                }
                settings::Outcome::GitAccounts => {
                    self.settings.open = false;
                    self.git.open_accounts();
                }
                _ => {}
            }
            if let settings::Outcome::SavePhone(p) = &out {
                // the Phone card applies as it is changed (the window stays open for the code)
                let p = p.clone();
                let turned_on = p.enabled && !self.cfg.settings.phone.enabled;
                self.edit(|c| c.settings.phone = p);
                // turned (back) on: start the page afresh, so a stopped one comes back too
                if turned_on {
                    if let Some(h) = &self.home {
                        phone_revive::revive(&h.dir);
                    }
                }
            }
            if matches!(out, settings::Outcome::RestartPhone) {
                if let Some(h) = &self.home {
                    phone_revive::revive(&h.dir);
                    self.note("restarting the phone page", false);
                }
            }
            if let settings::Outcome::Save(new) = out {
                let changed_login = new.startup.launch_with_windows
                    != self.cfg.settings.startup.launch_with_windows;
                self.edit(|c| c.settings = *new);
                if changed_login {
                    if let Ok(exe) = agentdeck_core::util::current_exe() {
                        match autostart::sync_launch_with_windows(
                            self.cfg.settings.startup.launch_with_windows,
                            &exe,
                        ) {
                            Ok(()) => self.note("settings saved", false),
                            Err(e) => self.note(format!("launch at login: {e:#}"), true),
                        }
                    }
                } else {
                    self.note("settings saved", false);
                }
            }
        }
        if self.close_dialog {
            self.close_dialog_ui(ui.ctx());
        }
        if self.ask.is_some() {
            self.ask_ui(ui.ctx());
        }
        if self.delete_pane.is_some() {
            self.delete_pane_ui(ui.ctx());
        }
        if self.script_ask.is_some() {
            self.script_dialog(ui.ctx());
        }
        if self.picture_ask.is_some() {
            self.picture_dialog(ui.ctx());
        }
        if self.init_repo_ask.is_some() {
            self.init_repo_ui(ui.ctx());
        }
        if !self.popped.is_empty() {
            let ctx = ui.ctx().clone();
            self.popout_windows(&ctx);
        }
        if let Some(d) = self.tasks.new.as_mut() {
            match tasks_ui::new_task_ui(ui.ctx(), d) {
                Some(true) => self.create_task(),
                Some(false) => self.tasks.new = None,
                None => {}
            }
        }
        if let Some(c) = self.tasks.confirm.clone() {
            match tasks_ui::confirm_ui(ui.ctx(), &c) {
                Some(true) => {
                    self.tasks.confirm = None;
                    self.run_task_op(c);
                }
                Some(false) => self.tasks.confirm = None,
                None => {}
            }
        }
        if self.doctor.is_some() {
            self.doctor_ui(ui.ctx());
        }
        self.agent_setup_ui(ui.ctx());
        self.machines_ui(ui.ctx());
        self.drop_ui(ui.ctx(), hovering, drop_pos);
        if self.restart_dialog {
            self.restart_dialog_ui(ui.ctx());
        }
        if self.switcher.open {
            self.switcher_window(ui.ctx());
        }
        self.help.show(ui.ctx());
        self.rename_dialog(ui.ctx());
        self.git_accounts_box(ui.ctx());
        self.ai_accounts_box(ui.ctx());
        self.account_switch_box(ui.ctx());
        let was_open = self.whats_new.open;
        match self.whats_new.show(ui.ctx(), &self.updater.state()) {
            Some(whats_new::Action::Check) => self.updater.check(ui.ctx(), false),
            Some(whats_new::Action::Install) => self.updater.install(ui.ctx()),
            Some(whats_new::Action::Restart) => {
                self.whats_new.open = false;
                if self.sessions.values().any(|s| s.is_hosted() && !s.exited()) {
                    self.restart_dialog = true;
                } else {
                    self.allow_close = true;
                    updater::restart(ui.ctx());
                }
            }
            None => {}
        }
        if was_open && !self.whats_new.open {
            self.save_ui_state(); // seen: don't show it again for this version
        }
        self.web.frame_end(ui.ctx());
        // browser tabs open again where they were, the page they were on
        if self.web.take_changed() {
            self.save_ui_state();
        }
    }
}

impl App {}

/// What the update popover asked for.
#[derive(Clone, Copy, PartialEq)]
enum UpdateAct {
    Install,
    WhatsNew,
    Restart,
    Retry,
}

/// The gear menu's items.
#[derive(Clone, Copy, PartialEq)]
enum MenuItem {
    Discover,
    Theme,
    Profiles,
    Settings,
    Update,
    Doctor,
}

/// What the space view's header and menus asked for.
#[derive(Clone, Copy, PartialEq)]
enum SpaceAct {
    Start,
    /// Start what starts with the space.
    StartAuto,
    Stop,
    EditPane,
    PaneStop,
    PaneRestart,
    NewPane,
    NewTask,
    Task(TaskAct),
    Review,
    EditSpace,
    Autostart,
}

/// What the top bar's tabs asked for.
enum TabAct {
    /// Show this tab.
    Show(String),
    /// Close it (a running program is stopped first).
    Close(String),
    /// Show the space's Overview.
    Overview(String),
}

enum CardAct {
    Start,
    Stop,
    Autostart(bool),
    Duplicate,
    Edit,
    Open,
    Folder,
    TempTerminal,
    Delete,
}

impl App {
    fn standard_view(&mut self, ui: &mut egui::Ui, shown: &agentdeck_core::theme::Theme) {
        let glass = theme::pal().glass;
        glass.backdrop(ui);
        let art = &shown.artwork;
        if let Some(home) = &self.home {
            artwork::sync(ui.ctx(), home.shared_dir(), art);
        }
        artwork::draw(ui.painter(), ui.max_rect(), 0, art);
        if art.desktop {
            self.desktop_bar(ui, art);
        }
        let mut inner;
        let ui = if art.inset > 0. {
            let rect = ui.available_rect_before_wrap();
            let gap = art
                .inset
                .min((rect.width() - 740.).max(0.) * 0.5)
                .min((rect.height() - 440.).max(0.) * 0.5);
            let r = rect.shrink(gap);
            ui.painter()
                .rect_filled(r.expand(1.), 3., Color32::from_black_alpha(135));
            inner = ui.new_child(egui::UiBuilder::new().max_rect(r));
            inner.shrink_clip_rect(r);
            &mut inner
        } else {
            ui
        };
        egui::Panel::top("topbar")
            .exact_size(40.0 + 11.0 * theme::room())
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(glass.tint(theme::chrome(), 0.0))
                    .inner_margin(egui::Margin {
                        left: theme::m(18.0),
                        right: theme::m(12.0),
                        top: theme::m(9.0),
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                let r = ui.max_rect();
                artwork::draw(
                    ui.painter(),
                    egui::Rect::from_min_max(
                        r.min - egui::vec2(theme::m(18.) as f32, theme::m(9.) as f32),
                        r.max + egui::vec2(theme::m(12.) as f32, 0.),
                    ),
                    2,
                    art,
                );
                if glass.enabled {
                    chrome::glass_bar(ui, |ui| self.top_bar(ui));
                } else {
                    self.top_bar(ui);
                }
            });
        // the board (Ctrl+Shift+B) before the sidebar (Ctrl+B): the one with more keys first
        if shortcuts::pressed(ui, "board") {
            self.toggle_board();
        }
        if shortcuts::pressed(ui, "sidebar") {
            self.toggle_sidebar();
        }
        // Esc closes the sidebar lying over a console, and isn't also typed into it
        if self
            .sidebar_peek
            .as_ref()
            .is_some_and(|p| *p == self.place())
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.sidebar_peek = None;
        }
        let mut strip = None;
        // the resizable panels' edges: no highlight line (they still resize, the cursor
        // says so). egui draws it with the parent's hovered/active stroke, so those are
        // blank while the panels are laid out, and the panels' own contents get the
        // normal style back.
        let normal_style = ui.style().clone();
        {
            let v = &mut ui.style_mut().visuals.widgets;
            v.hovered.fg_stroke = egui::Stroke::NONE;
            v.active.fg_stroke = egui::Stroke::NONE;
        }
        use agentdeck_core::theme::StatusPosition;
        let right = shown.layout.sidebar_right;
        let status = if self.cfg.settings.bottom_bar {
            shown.layout.status_position
        } else {
            StatusPosition::Hidden
        };
        let spaces = |id: &'static str| {
            if right {
                egui::Panel::right(id)
            } else {
                egui::Panel::left(id)
            }
        };
        if self.rail_shown() {
            let shown_strip = spaces("spaces-slim")
                .resizable(false)
                .exact_size(52.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(glass.tint(theme::chrome(), 0.85))
                        .inner_margin(egui::Margin::symmetric(4, 4)),
                )
                .show(ui, |ui| {
                    ui.set_style(normal_style.clone());
                    self.sidebar_rail(ui)
                });
            strip = Some(shown_strip.response.rect);
        } else {
            spaces("spaces")
                .resizable(true)
                .default_size(theme::sidebar_width())
                .size_range(180.0..=600.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(glass.tint(theme::chrome(), 0.85))
                        .inner_margin(egui::Margin {
                            left: theme::m(18.0),
                            right: theme::m(12.0),
                            top: theme::m(9.0),
                            // with the bottom bar, its footer row sits on the bar's line
                            bottom: if status == StatusPosition::Bottom {
                                bar_bottom() - 2
                            } else {
                                theme::m(16.0)
                            },
                        }),
                )
                .show(ui, |ui| {
                    ui.set_style(normal_style.clone());
                    artwork::draw(ui.painter(), ui.max_rect(), 1, art);
                    if art.desktop {
                        self.desktop_sessions(ui);
                    }
                    self.sidebar(ui)
                });
        }
        if self.editor.is_none() {
            self.editor_shown = None;
        }
        if self.editor.is_some() {
            let mut outcome = editor::Outcome::Keep;
            (if shown.layout.editor_left {
                egui::Panel::left("editor")
            } else {
                egui::Panel::right("editor")
            })
            .resizable(true)
            .default_size(theme::editor_width())
            // never squeeze the console or the cards into a sliver
            .size_range(320.0..=(ui.ctx().content_rect().width() * 0.5).max(340.0))
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(glass.tint(theme::chrome(), 0.0))
                    .inner_margin(egui::Margin {
                        left: 0,
                        right: theme::m(14.0),
                        top: 0,
                        // ending where the console does: the status bar is drawn after
                        bottom: if status == StatusPosition::Bottom {
                            27 + bar_bottom() + theme::m(5.0)
                        } else {
                            theme::m(5.0)
                        },
                    }),
            )
            .show(ui, |ui| {
                ui.set_style(normal_style.clone());
                egui::Frame::new()
                    .fill(glass.tint(theme::panel(), 1.0))
                    .corner_radius(theme::panel_radius())
                    .inner_margin(egui::Margin::symmetric(theme::m(20.0), theme::m(8.0)))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        // title and close button pinned at the top, outside the scrolling content
                        let mut close = false;
                        let title = editor::take_pinned_title(ui.ctx());
                        ui.add_space(8.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 30.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if chrome::close_x(ui).clicked() {
                                    close = true;
                                }
                                // the title takes the rest of the row, cut with "…" if long
                                ui.with_layout(
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(title)
                                                    .size(crate::theme::fs(18.0))
                                                    .strong(),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                            },
                        );
                        ui.add_space(4.0);
                        if close {
                            outcome = editor::Outcome::Close;
                            return;
                        }
                        let form = self.editor.as_ref().map(editor::Editor::identity);
                        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                        if form != self.editor_shown {
                            self.editor_shown = form;
                            scroll = scroll.vertical_scroll_offset(0.0);
                        }
                        scroll.show(ui, |ui| {
                            // leave room for the scrollbar so it never covers buttons or fields
                            ui.set_max_width(ui.available_width() - 16.0);
                            let cfg = self.cfg.clone();
                            let layouts = self.layout_choices();
                            if let Some(editor::Editor::Theme(d)) = &mut self.editor {
                                (d.layouts, d.layout_now) = layouts;
                            }
                            if let Some(ed) = &mut self.editor {
                                outcome = match ed {
                                    editor::Editor::Space(d) => d.ui(ui, &cfg),
                                    editor::Editor::Pane(d) => d.ui(ui, &cfg),
                                    editor::Editor::Profiles(d) => d.ui(ui, &cfg),
                                    editor::Editor::Theme(d) => d.ui(ui),
                                    editor::Editor::Discover(d) => d.ui(ui, &cfg),
                                };
                            }
                            // a layout picked in the Theme panel
                            let picked = match &mut self.editor {
                                Some(editor::Editor::Theme(d)) => {
                                    (d.layout_pick.take(), std::mem::take(&mut d.layout_install))
                                }
                                _ => (None, false),
                            };
                            if let Some(name) = picked.0 {
                                self.pick_layout(&name);
                            }
                            if picked.1 {
                                self.open_layout_installer();
                            }
                            // breathing room below the buttons at the end of the panel
                            ui.add_space(24.0);
                        });
                    });
            });
            match outcome {
                editor::Outcome::Keep => {}
                editor::Outcome::GitAccounts => self.git.open_accounts(),
                editor::Outcome::Close => {
                    let was_theme = matches!(self.editor, Some(editor::Editor::Theme(_)));
                    self.editor = None;
                    if was_theme {
                        self.load_theme(); // drop the preview
                    }
                }
                editor::Outcome::SaveKeepOpen(c, msg) => match self.save_config(c) {
                    Ok(()) => self.note(msg, false),
                    Err(problems) => {
                        if let Some(ed) = &mut self.editor {
                            ed.set_problems(problems);
                        }
                    }
                },
                editor::Outcome::ThemeModes(auto, dark, light) => {
                    self.edit(|c| {
                        c.settings.theme_auto = auto;
                        c.settings.theme_dark = dark;
                        c.settings.theme_light = light;
                    });
                    self.load_theme();
                }
                editor::Outcome::UseTheme(name) => {
                    self.editor = None;
                    let light = self.system_light;
                    self.edit(|c| c.settings.use_theme(&name, light));
                    self.load_theme();
                    self.note(format!("theme '{name}' in use"), false);
                }
                editor::Outcome::SaveTheme(t) => {
                    if let Some(h) = self.home.clone() {
                        match agentdeck_core::theme::save(h.shared_dir(), &t) {
                            Ok(_) => {
                                self.editor = None;
                                let light = self.system_light;
                                self.edit(|c| c.settings.use_theme(&t.name, light));
                                self.load_theme();
                                self.note(format!("theme '{}' saved and in use", t.name), false);
                            }
                            Err(e) => {
                                if let Some(ed) = &mut self.editor {
                                    ed.set_problems(vec![format!("{e:#}")]);
                                }
                            }
                        }
                    }
                }
                editor::Outcome::Save(mut c, msg) => {
                    agentdeck_core::accounts::ensure_all(&mut c, &self.cfg);
                    let ran_as = self.running_accounts();
                    let new_space = match &self.editor {
                        Some(editor::Editor::Space(_)) => c
                            .spaces
                            .iter()
                            .find(|s| self.cfg.space(&s.id).is_none())
                            .map(|s| s.id.clone()),
                        _ => None,
                    };
                    match self.save_config(c) {
                        Ok(()) => {
                            self.editor = None;
                            self.ask_to_switch(ran_as);
                            if let Some(id) = new_space {
                                self.selected = Some(id);
                            }
                            self.note(msg, false);
                        }
                        Err(problems) => {
                            if let Some(ed) = &mut self.editor {
                                ed.set_problems(problems);
                            }
                        }
                    }
                }
            }
        }
        ui.set_style(normal_style);
        if status != StatusPosition::Hidden {
            // off the window's bottom edge by the same margin the panels keep
            (if status == StatusPosition::Top {
                egui::Panel::top("status-top")
            } else {
                egui::Panel::bottom("bottombar")
            })
            .exact_size(27.0 + f32::from(bar_bottom()))
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    // see-through like the top bar: painted solid, it cut the glow behind
                    // the window with a hard line
                    .fill(glass.tint(theme::chrome(), 0.0))
                    .inner_margin(egui::Margin {
                        left: 4,
                        right: theme::m(14.0),
                        top: 2,
                        bottom: bar_bottom(),
                    }),
            )
            .show(ui, |ui| {
                artwork::draw(ui.painter(), ui.max_rect(), 2, art);
                self.bottom_bar(ui)
            });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(glass.tint(theme::chrome(), 0.0)).inner_margin(egui::Margin { left: if right {theme::m(14.)}else{0}, right: if right {0}else{theme::m(14.)}, top: 0, bottom: theme::m(5.0) }))
            .show(ui, |ui| {
              glass.panel_corner(ui);
              egui::Frame::new()
                .fill(glass.panel())
                .corner_radius(theme::panel_radius())
                .inner_margin(egui::Margin { left: theme::m(shown.layout.workspace_padding), right: theme::m(shown.layout.workspace_padding), top: theme::m(14.0), bottom: theme::m(9.0) })
                .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if art.inset == 0. { artwork::draw(ui.painter(), ui.max_rect(), 0, art); }
                if let Some(e) = self.load_error.clone() {
                    egui::Frame::new().fill(theme::darken(theme::failed())).corner_radius(6.0).inner_margin(10).show(ui, |ui| {
                        ui.label(RichText::new("The config file has a problem — showing the last good version.").strong());
                        ui.label(RichText::new(e).monospace().small());
                    });
                }
                if self.board_open {
                    self.board_view(ui);
                } else {
                    self.space_view(ui);
                }
                });
            });
        // last, over everything laid out
        if let Some(strip) = strip.filter(|_| self.narrow) {
            let bottom = if status == StatusPosition::Bottom {
                bar_bottom() - 2
            } else {
                theme::m(16.0)
            };
            self.sidebar_over(ui, strip, right, bottom, art.desktop);
        }
    }
}

#[cfg(test)]
mod tests_short {
    #[test]
    fn a_long_line_is_cut_in_the_middle() {
        let fits = |s: &str| s.chars().count() <= 10;
        assert_eq!(super::elide_middle("short", fits), "short");
        assert_eq!(super::elide_middle("abcdefghijklmnñ", fits), "abc…jklmnñ");
    }

    #[test]
    fn short_names_are_cut_between_characters() {
        assert_eq!(super::short("abc"), "abc");
        assert_eq!(super::short("abcdefgñ-session-name"), "abcdefgñ…");
        assert_eq!(super::short("ññññññññ"), "ññññññññ");
    }
}
