//! AgentDeck window (milestone 2): spaces sidebar, pane cards with live status,
//! start/stop, autostart toggles, Ctrl+K command palette, live reload of the config.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod browser_ui;
mod chrome;
mod claude_color;
mod codex_usage;
mod console_text;
mod discover_panel;
mod drop_import;
mod editor;
mod git_ui;
mod glass;
mod help;
mod host;
mod kit;
mod notify;
mod osc_notify;
mod palette;
mod phone_revive;
mod repos_ui;
mod settings;
mod shortcuts;
mod single;
mod split;
mod switcher;
mod sysstats;
mod tasks_ui;
mod terminal;
mod theme;
mod theme_editor;
mod updater;
mod usage;
// GNU builds only: with MSVC the bindings link the loader in (WebView2LoaderStatic.lib)
#[cfg(all(windows, target_env = "gnu"))]
mod webview2_loader;
mod whats_new;

use agentdeck_core::launch;
use agentdeck_core::live::{Live, PaneLive, State};
use agentdeck_core::*;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use std::collections::{BTreeMap, BTreeSet, HashSet};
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
    let see_through = Home::locate()
        .ok()
        .and_then(|h| {
            let cfg = h.load().ok()?;
            agentdeck_core::theme::load(h.shared_dir(), &cfg.settings.theme).ok()
        })
        .is_some_and(|t| t.window.opacity < 0.999);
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
    eframe::run_native(
        "AgentDeck",
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    )
}

pub struct App {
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
    last_ready_check: Instant,
    /// `--start <target>` from the command line, run after autostart.
    start_arg: Option<(String, bool)>,
    /// Sidebar collapsed to a slim strip (remembered in state/ui.json).
    sidebar_slim: bool,
    /// The update card was closed for this update state (see `update_key`).
    update_dismissed: Option<String>,
    /// Space being dragged in the sidebar to reorder it.
    drag_space: Option<String>,
    /// Pane card being dragged ("space/pane").
    drag_pane: Option<String>,
    /// Tab being dragged in the top bar ("space/pane").
    drag_tab: Option<String>,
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
    temp_consoles: HashSet<String>,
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
    /// A pane waiting for the yes of "Delete pane…" (space, pane).
    delete_pane: Option<(String, String)>,
    /// Consoles shown in a window of their own (not in their tab).
    popped: HashSet<String>,
    /// Where a console dragged out of the window opens its own (screen position, points).
    popped_at: std::collections::HashMap<String, egui::Pos2>,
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
    /// Last measured height of each pane card, for the drag layout.
    card_h: std::collections::HashMap<String, f32>,
    updater: updater::Updater,
    /// Width the sidebar had last frame (the top bar lines up with it).
    sidebar_w: f32,
    /// The tab strip last frame (the mouse wheel over it scrolls the tabs sideways), and a
    /// scroll position to jump to (a hidden-tabs count was clicked).
    tab_strip: Option<egui::Rect>,
    tab_scroll_to: Option<f32>,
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
    /// What was running last time (read before the first scan overwrites it).
    restore_targets: Vec<String>,
    close_dialog: bool,
    allow_close: bool,

    ctx: egui::Context,
    theme: agentdeck_core::theme::Theme,
    theme_mtime: Option<SystemTime>,
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        let (home, err) = match Home::locate() {
            Ok(h) => (Some(h), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let mut app = App {
            home,
            cfg: Config::default(),
            load_error: err,
            config_mtime: None,
            last_file_check: Instant::now() - Duration::from_secs(10),
            live: Live::new().ok(),
            running: BTreeMap::new(),
            last_scan: Instant::now() - Duration::from_secs(10),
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
            last_ready_check: Instant::now(),
            start_arg: None,
            sidebar_slim: false,
            update_dismissed: None,
            drag_space: None,
            drag_pane: None,
            drag_tab: None,
            broadcast: Default::default(),
            claude_watch: Default::default(),
            console_started: Default::default(),
            codex_watch: Default::default(),
            color_sync: Default::default(),
            split_drop: None,
            splits: Default::default(),
            attention: Default::default(),
            agent_busy: Default::default(),
            bell_busy: Default::default(),
            public_seen: (0, None),
            agent_notified: Default::default(),
            exit_seen: HashSet::new(),
            ready_seen: HashSet::new(),
            crash_seen: HashSet::new(),
            quiet_until: BTreeMap::new(),
            web: browser_ui::Browsers::new(None),
            last_crash_scan: Instant::now(),
            hwnd: 0,
            tray: notify::Tray::default(),
            drop_offer: None,
            keep_consoles: false,
            temp_consoles: HashSet::new(),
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
            init_repo_ask: None,
            popped: Default::default(),
            popped_at: Default::default(),
            drag_ptr: None,
            acct_cache: Default::default(),
            mismatch: Default::default(),
            mismatch_busy: Default::default(),
            tasks: Default::default(),
            tasks_hidden: HashSet::new(),
            work: Default::default(),
            sysstats: Default::default(),
            meter_roll: None,
            chip_roll: None,
            work_since: Default::default(),
            reopen: Vec::new(),
            open_saved: Vec::new(),
            claude_ids: Default::default(),
            resume_next: Default::default(),
            resumed: Default::default(),
            opened: SystemTime::now(),
            quitting: false,
            tray_ready: false,
            switcher: Default::default(),
            switcher_before: None,
            recent_spaces: Vec::new(),
            hotkey_applied: None,
            hotkey_checked: true,
            told_tray: false,
            restart_dialog: false,
            whats_new: Default::default(),
            help: Default::default(),
            drag_off: 0.0,
            card_h: Default::default(),
            updater: updater::Updater::new(),
            sidebar_w: 260.0,
            tab_strip: None,
            tab_scroll_to: None,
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
            settings: settings::SettingsWindow::default(),
            pending_autostart: None,
            restore_targets: Vec::new(),
            close_dialog: false,
            allow_close: false,
            ctx: ctx.clone(),
            theme: agentdeck_core::theme::Theme::default(),
            theme_mtime: None,
        };
        if let Some(h) = &app.home {
            if let Err(e) = h.ensure() {
                app.load_error = Some(format!("{e:#}"));
            }
        }
        app.reload();
        app.load_theme();
        // updates: remove copies left by a previous update, then check (at most once a day)
        let store = agentdeck_core::packaged::is_packaged();
        if !store {
            if let Ok(dir) = agentdeck_core::update::install_dir() {
                agentdeck_core::update::cleanup_old(&dir);
            }
        }
        if let (false, Some(h)) = (store, &app.home) {
            let up = &app.cfg.settings.updates;
            if up.check_on_start && agentdeck_core::update::due(&h.dir) {
                agentdeck_core::update::mark_checked(&h.dir);
                app.updater.check(ctx, up.auto_install);
            }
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
        let saved_web: Vec<serde_json::Value> = Some(&ui_saved)
            .and_then(|v| serde_json::from_value(v["web_tabs"].clone()).ok())
            .unwrap_or_default();
        for w in saved_web {
            let (Some(space), Some(url)) = (w["space"].as_str(), w["url"].as_str()) else {
                continue;
            };
            if app.cfg.space(space).is_some() {
                let id = app.web.open(space, url, w["id"].as_str());
                // tabs from before browser panes: they become panes
                app.ensure_web_pane(&id);
            }
        }
        let st = app.cfg.settings.startup.clone();
        let delay = util::parse_duration(&st.startup_delay).unwrap_or_default();
        app.pending_autostart = Some(Instant::now() + delay);
        if let Ok(exe) = std::env::current_exe() {
            if let Err(e) = autostart::sync_launch_with_windows(st.launch_with_windows, &exe) {
                app.note(format!("launch with Windows: {e:#}"), true);
            }
        }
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
            app.claude_ids = serde_json::from_value(read_state(&h.dir, "claude_sessions.json"))
                .unwrap_or_default();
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

    /// App-level autostart, once, after the configured delay.
    fn run_autostart(&mut self) {
        // consoles open when the PC restarted come back whatever starts with the app
        self.reopen_consoles();
        match self.cfg.settings.startup.on_app_start {
            OnAppStart::Nothing => {}
            OnAppStart::Restore => {
                let targets = std::mem::take(&mut self.restore_targets);
                for t in &targets {
                    let exists = self.cfg.pane_at(t).is_some();
                    if exists {
                        self.start(t, false);
                    }
                }
                if !targets.is_empty() {
                    self.note(format!("restored {} pane(s)", targets.len()), false);
                }
            }
            OnAppStart::Autostart => {
                let mut skipped = Vec::new();
                for d in autostart::plan(&self.cfg) {
                    if d.start {
                        self.start(&d.space, true);
                    } else {
                        skipped.push(format!("{} ({})", d.space, d.reason));
                    }
                }
                if !skipped.is_empty() {
                    self.note(format!("not autostarted: {}", skipped.join(", ")), false);
                }
            }
        }
    }

    /// Open again the consoles that were open when the PC restarted; Claude panes resume
    /// the session they had.
    fn reopen_consoles(&mut self) {
        let list = std::mem::take(&mut self.reopen);
        let mut n = 0;
        for t in &list {
            let Some(pane) = self.cfg.pane_at(t) else {
                continue;
            };
            if self.sessions.get(t).is_some_and(|s| !s.exited()) {
                continue;
            }
            let fresh = pane.agent.as_ref().is_some_and(|a| {
                a.resume.is_none() && matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude)
            });
            if let Some(id) = self.claude_ids.get(t).filter(|_| fresh) {
                self.resume_next.insert(t.clone(), id.clone());
            }
            self.start(t, false);
            n += 1;
        }
        if n > 0 {
            self.note(
                format!("opened {n} console(s) again, as before the restart"),
                false,
            );
        }
    }

    /// The session a Claude pane had last (followed by its watch, or saved before), when the
    /// pane has no fixed `resume` and the session's file still exists.
    fn last_claude_session(&self, space: &str, pane: &str) -> Option<String> {
        let a = self.cfg.space(space)?.pane(pane)?.agent.as_ref()?;
        if a.resume.is_some() || !matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude) {
            return None;
        }
        let id = self.claude_ids.get(&format!("{space}/{pane}"))?;
        claude_color::resumed_file(id).map(|_| id.clone())
    }

    /// Keep state/last_run.json (consoles open) and state/claude_sessions.json current.
    fn save_open(&mut self) {
        let Some(h) = self.home.clone() else { return };
        // when each console was first seen ended: one that ended moments ago still counts
        // as open (a PC shutting down ends the consoles before the window)
        let now = Instant::now();
        for (t, s) in &self.sessions {
            if s.exited() {
                self.ended_at.entry(t.clone()).or_insert(now);
            } else {
                self.ended_at.remove(t);
            }
        }
        self.ended_at.retain(|t, _| self.sessions.contains_key(t));
        let mut open: Vec<String> = self
            .sessions
            .iter()
            .filter(|(t, _)| !self.temp_consoles.contains(*t))
            .filter(|(t, s)| {
                !s.exited()
                    || self
                        .ended_at
                        .get(*t)
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(20))
            })
            .map(|(t, _)| t.clone())
            .collect();
        open.sort();
        if open != self.open_saved {
            write_state(
                &h.dir,
                "last_run.json",
                &serde_json::json!({ "clean": false, "consoles": open }),
            );
            self.open_saved = open;
        }
        let mut changed = false;
        for (t, w) in &self.claude_watch {
            // what Claude itself told its status line in this console wins over the guess
            // from the newest file in the folder (two Claudes in one folder, /clear, /resume)
            let told = self.console_started.get(t).and_then(|started| {
                let since = started.checked_sub(Duration::from_secs(5))?;
                h.console_session(t).filter(|(_, at)| *at >= since)
            });
            if let Some((id, _)) = &told {
                w.prefer(id);
            }
            if let Some(id) = told.map(|(id, _)| id).or_else(|| w.session()) {
                if self.claude_ids.get(t) != Some(&id) {
                    self.claude_ids.insert(t.clone(), id);
                    changed = true;
                }
            }
        }
        if changed {
            write_state(
                &h.dir,
                "claude_sessions.json",
                &serde_json::to_value(&self.claude_ids).unwrap_or_default(),
            );
        }
    }

    // ------------------------------------------------------------ data

    fn reload(&mut self) {
        let Some(h) = &self.home else { return };
        self.config_mtime = std::fs::metadata(h.config_path())
            .and_then(|m| m.modified())
            .ok();
        match h.load() {
            Ok(c) => {
                self.cfg = c;
                self.config_changed();
                self.load_error = None;
            }
            Err(e) => self.load_error = Some(format!("{e:#}")),
        }
        if self
            .selected
            .as_ref()
            .is_none_or(|s| self.cfg.space(s).is_none())
        {
            self.selected = self.cfg.spaces.first().map(|s| s.id.clone());
        }
    }

    fn theme_file(&self) -> Option<PathBuf> {
        self.home
            .as_ref()
            .map(|h| agentdeck_core::theme::file_path(h.shared_dir(), &self.cfg.settings.theme))
    }

    /// Load and apply the theme named in settings (file or built-in).
    fn load_theme(&mut self) {
        let Some(h) = self.home.clone() else { return };
        let name = self.cfg.settings.theme.clone();
        self.theme_mtime = self
            .theme_file()
            .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        match agentdeck_core::theme::load(h.shared_dir(), &name) {
            Ok(t) => self.theme = t,
            Err(e) => {
                self.note(format!("{e:#} — using the default theme"), true);
                self.theme = agentdeck_core::theme::Theme::default();
            }
        }
        let editing_theme = matches!(self.editor, Some(editor::Editor::Theme(_)));
        if !editing_theme {
            for n in theme::apply(&self.ctx, &self.theme) {
                self.note(n, true);
            }
        }
    }

    /// Reload when the file changed on disk (CLI, AI, editor) — checked once a second.
    fn watch_file(&mut self) {
        if self.last_file_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_file_check = Instant::now();
        let Some(h) = &self.home else { return };
        let m = std::fs::metadata(h.config_path())
            .and_then(|m| m.modified())
            .ok();
        if m != self.config_mtime {
            let old_theme = self.cfg.settings.theme.clone();
            self.reload();
            self.note("config reloaded", false);
            if self.cfg.settings.theme != old_theme {
                self.load_theme();
            }
        }
        let tm = self
            .theme_file()
            .and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if tm != self.theme_mtime {
            self.load_theme();
            self.note("theme reloaded", false);
        }
    }

    /// What runs (the exec-pane supervisors and their programs). Every frame: the background
    /// scan's snapshot when it changed. `force`: scan now, on this thread (after a start or a
    /// stop the window must see it at once; rare).
    fn scan(&mut self, force: bool) {
        if force {
            self.last_scan = Instant::now();
            if let Some(l) = &mut self.live {
                self.running = l.scan();
            }
        } else if let Some(m) = self.scanned.lock().ok().and_then(|mut s| s.take()) {
            self.running = m;
        } else {
            return;
        }
        // remember for on_app_start = "restore" (not before restore has run), when it changed
        if self.pending_autostart.is_none() {
            let keys: Vec<String> = self.running.keys().cloned().collect();
            if keys != self.running_saved {
                if let Some(h) = &self.home {
                    let _ = h.save_running(&keys);
                }
                self.running_saved = keys;
            }
        }
    }

    /// The process scan, off the window's thread: it reads every process of the PC, which took
    /// tens of milliseconds every 1.5 seconds on the thread that draws. It hands over a snapshot
    /// only when something changed, and only then asks for a frame.
    fn start_scanner(&self, ctx: &egui::Context) {
        // the console host's list, every 2 seconds
        if let Some(home) = self.home.as_ref().map(|h| h.dir.clone()) {
            let listed = self.host_listed.clone();
            std::thread::Builder::new()
                .name("console host list".into())
                .spawn(move || loop {
                    let l = agentdeck_core::console::list(&home);
                    if let Ok(mut s) = listed.lock() {
                        *s = l;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                })
                .ok();
        }
        let slot = self.scanned.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("process scan".into())
            .spawn(move || {
                let Ok(mut live) = Live::new() else { return };
                let mut last: Option<BTreeMap<String, PaneLive>> = None;
                loop {
                    let now = live.scan();
                    let changed = last.as_ref().is_none_or(|l| {
                        l.len() != now.len()
                            || l.iter().zip(now.iter()).any(|((ka, a), (kb, b))| {
                                ka != kb
                                    || a.state != b.state
                                    || a.supervisor_pid != b.supervisor_pid
                                    || a.child_pids != b.child_pids
                            })
                    });
                    if changed {
                        if let Ok(mut s) = slot.lock() {
                            *s = Some(now.clone());
                        }
                        ctx.request_repaint();
                        last = Some(now);
                    }
                    std::thread::sleep(Duration::from_millis(1500));
                }
            })
            .ok();
    }

    fn note(&mut self, msg: impl Into<String>, error: bool) {
        let msg = msg.into();
        if let Some(h) = &self.home {
            agentdeck_core::log::write(&h.dir, if error { "window error" } else { "window" }, &msg);
        }
        self.message = Some((msg, error, Instant::now()));
    }

    /// Change the config and save it (validated + backed up by core).
    fn edit(&mut self, f: impl FnOnce(&mut Config)) {
        let Some(h) = self.home.clone() else { return };
        let mut c = self.cfg.clone();
        f(&mut c);
        match h.save(&c) {
            Ok(()) => {
                self.cfg = c;
                self.config_changed();
                self.config_mtime = std::fs::metadata(h.config_path())
                    .and_then(|m| m.modified())
                    .ok();
            }
            Err(e) => self.note(format!("not saved: {e:#}"), true),
        }
    }

    /// Save a whole new config from an editor. Returns the problems if core rejects it.
    fn save_config(&mut self, c: Config) -> Result<(), Vec<String>> {
        let Some(h) = self.home.clone() else {
            return Err(vec!["no config folder".into()]);
        };
        match h.save(&c) {
            Ok(()) => {
                self.cfg = c;
                self.config_changed();
                self.config_mtime = std::fs::metadata(h.config_path())
                    .and_then(|m| m.modified())
                    .ok();
                if self
                    .selected
                    .as_ref()
                    .is_none_or(|s| self.cfg.space(s).is_none())
                {
                    self.selected = self.cfg.spaces.first().map(|s| s.id.clone());
                }
                Ok(())
            }
            Err(e) => Err(match e.downcast_ref::<store::ProblemsError>() {
                Some(p) => p.0.iter().map(|p| p.to_string()).collect(),
                None => vec![format!("{e:#}")],
            }),
        }
    }

    /// Move a space so it ends up at index `to` (0 = first).
    /// Move a space before another (None: to the end); tasks stay right under their space.
    fn move_space_before(&mut self, id: &str, before: Option<&str>) {
        let (id, before) = (id.to_string(), before.map(String::from));
        self.edit(|c| {
            if let Some(i) = c.spaces.iter().position(|s| s.id == id) {
                let sp = c.spaces.remove(i);
                let at = before
                    .and_then(|b| c.spaces.iter().position(|s| s.id == b))
                    .unwrap_or(c.spaces.len());
                c.spaces.insert(at, sp);
            }
            // each space followed by its tasks
            let all = std::mem::take(&mut c.spaces);
            let ids: HashSet<String> = all.iter().map(|s| s.id.clone()).collect();
            let (tasks, tops): (Vec<Space>, Vec<Space>) = all
                .into_iter()
                .partition(|s| s.parent().is_some_and(|p| ids.contains(p)));
            for t in tops {
                let tid = t.id.clone();
                c.spaces.push(t);
                c.spaces.extend(
                    tasks
                        .iter()
                        .filter(|x| x.parent() == Some(tid.as_str()))
                        .cloned(),
                );
            }
        });
    }

    #[allow(dead_code)]
    fn move_space_to(&mut self, id: &str, to: usize) {
        let id = id.to_string();
        if self.cfg.spaces.iter().position(|s| s.id == id) == Some(to) {
            return;
        }
        self.edit(|c| {
            if let Some(i) = c.spaces.iter().position(|s| s.id == id) {
                let sp = c.spaces.remove(i);
                let to = to.min(c.spaces.len());
                c.spaces.insert(to, sp);
            }
        });
    }

    /// Move a pane so it ends up at index `to` within its space.
    fn move_pane_to(&mut self, space: &str, pane: &str, to: usize) {
        let (space, pane) = (space.to_string(), pane.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&space) {
                if let Some(i) = s.panes.iter().position(|p| p.id == pane) {
                    if i != to {
                        let p = s.panes.remove(i);
                        let to = to.min(s.panes.len());
                        s.panes.insert(to, p);
                    }
                }
            }
        });
    }

    fn duplicate_pane(&mut self, space: &str, pane: &str) {
        let (space, pane) = (space.to_string(), pane.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&space) {
                if let Some(i) = s.panes.iter().position(|p| p.id == pane) {
                    let mut copy = s.panes[i].clone();
                    let mut n = 2;
                    while s.panes.iter().any(|p| p.id == format!("{pane}-{n}")) {
                        n += 1;
                    }
                    copy.id = format!("{pane}-{n}");
                    copy.name = copy.name.map(|x| format!("{x} {n}"));
                    s.panes.insert(i + 1, copy);
                }
            }
        });
    }

    pub fn open_editor_for(&mut self, t: &str) {
        match t {
            "new" => self.new_space(),
            "theme" => self.open_theme_editor(),
            "discover" => self.open_discover(),
            "doctor" => self.run_doctor(),
            "settings" => {
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
                self.settings
                    .set_accounts(agentdeck_core::accounts::list(&self.cfg));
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
                theme_editor::ThemeDraft::new(h.dir.clone(), &self.theme),
            )));
        }
    }

    pub fn new_space(&mut self) {
        self.editor = Some(editor::Editor::Space(Box::new(
            editor::SpaceDraft::new_space(&self.cfg),
        )));
    }

    pub fn start(&mut self, target: &str, autostart_only: bool) {
        let Ok(t) = target.parse::<Target>() else {
            return;
        };
        let Some(exe) = self.cli.clone() else {
            self.note(
                "agentdeck.exe (the CLI) was not found next to the app or on PATH",
                true,
            );
            return;
        };
        self.scan(true);
        let mut running: HashSet<String> = self.running.keys().cloned().collect();
        running.extend(
            self.sessions
                .iter()
                .filter(|(_, s)| !s.exited())
                .map(|(k, _)| k.clone()),
        );
        let order = match launch::plan_start(&self.cfg, &t, autostart_only, true) {
            Ok(o) => o,
            Err(e) => return self.note(format!("{e:#}"), true),
        };
        // embedded panes: a terminal tab here; the rest: Windows Terminal
        let mut skip = running.clone();
        let mut started = 0;
        let mut last = None;
        for (s, p) in &order {
            let tgt = format!("{s}/{p}");
            if running.contains(&tgt) {
                continue;
            }
            // a browser pane: its tab (on the page it was on, else its own address)
            let web_url = self
                .cfg
                .space(s)
                .and_then(|sp| sp.pane(p))
                .filter(|pn| pn.kind == PaneKind::Web)
                .map(|pn| pn.url.clone().unwrap_or_default());
            if let Some(url) = web_url {
                if !self.web.has(&tgt) {
                    self.web.open(s, &url, Some(&tgt));
                    started += 1;
                }
                skip.insert(tgt.clone());
                last = Some(tgt);
                continue;
            }
            let spec = match launch::resolve(&self.cfg, s, p) {
                Ok(x) => x,
                Err(e) => {
                    self.note(format!("{tgt}: {e:#}"), true);
                    continue;
                }
            };
            if spec.open_in != OpenIn::Embedded {
                continue;
            }
            skip.insert(tgt.clone());
            if !spec.cwd.is_dir() {
                self.note(
                    format!("{tgt}: folder {} does not exist", spec.cwd.display()),
                    true,
                );
                continue;
            }
            if let Some(h) = &self.home {
                let _ = std::fs::remove_file(h.ready_marker(&tgt));
            }
            self.ready_marked.remove(&tgt);
            let mut args = vec!["exec-pane".to_string(), tgt.clone()];
            // a Claude pane without its own `resume` picks up the session it had last, on
            // every start (not only after a reboot): by the session's name when it has a
            // unique one, else by id
            let resume = self
                .resume_next
                .remove(&tgt)
                .or_else(|| self.last_claude_session(s, p));
            match resume {
                Some(id) => {
                    args.extend([
                        "--resume".to_string(),
                        agentdeck_core::discover::claude_resume_arg(&id),
                    ]);
                    self.resumed.insert(tgt.clone(), id);
                }
                None => {
                    self.resumed.remove(&tgt);
                }
            }
            // in the background host when on (falls back to a console in this window)
            let hosted = match (&self.home, self.cfg.settings.background_consoles) {
                (Some(h), true) => match terminal::Session::hosted(
                    &self.ctx,
                    &h.dir,
                    &tgt,
                    Some((&exe, &args, &spec.cwd)),
                ) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        agentdeck_core::log::write(
                            &h.dir,
                            "window",
                            &format!("{tgt}: console host unavailable, using the window: {e:#}"),
                        );
                        None
                    }
                },
                _ => None,
            };
            let spawned = match hosted {
                Some(s) => Ok(s),
                None => terminal::Session::spawn(
                    &self.ctx,
                    &tgt,
                    &exe,
                    &args,
                    &spec.cwd,
                    Default::default(),
                ),
            };
            match spawned {
                Ok(sess) => {
                    self.sessions.insert(tgt.clone(), sess);
                    // a fresh run: its end and errors get reported again
                    self.exit_seen.remove(&tgt);
                    self.crash_seen.remove(&tgt);
                    self.attention.remove(&tgt);
                    self.agent_notified.remove(&tgt);
                    started += 1;
                    last = Some(tgt.clone());
                }
                Err(e) => self.note(format!("{tgt}: could not open a terminal: {e:#}"), true),
            }
        }
        let wt = match launch::start(&self.cfg, &t, autostart_only, true, &skip, &exe, false) {
            Ok(w) => w.iter().map(|w| w.panes.len()).sum(),
            Err(e) => {
                self.note(format!("{e:#}"), true);
                0
            }
        };
        if let Some(l) = last {
            // show the terminal of what was asked for (or the last one started)
            let show = if t.pane.is_some()
                && (self.sessions.contains_key(target) || self.web.has(target))
            {
                target.to_string()
            } else {
                l
            };
            self.tabs.insert(t.space.clone(), Some(show));
        }
        match (started, wt) {
            (0, 0) => self.note(format!("{target}: already running"), false),
            (e, 0) => self.note(format!("started {e} pane(s) of {target}"), false),
            (0, w) => self.note(
                format!("started {w} pane(s) of {target} in Windows Terminal"),
                false,
            ),
            (e, w) => self.note(
                format!("started {e} pane(s) here and {w} in Windows Terminal"),
                false,
            ),
        }
        self.last_scan = Instant::now() - Duration::from_millis(1000); // rescan soon
    }

    /// Stop a pane or a whole space. Terminals inside the window get Ctrl+C first (per
    /// the pane's stop_signal) and are force-killed after stop_timeout.
    pub fn stop(&mut self, target: &str) {
        let targets: Vec<String> = if target.contains('/') {
            vec![target.to_string()]
        } else {
            self.cfg
                .space(target)
                .map(|s| {
                    s.panes
                        .iter()
                        .map(|p| format!("{}/{}", s.id, p.id))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut killed = 0;
        let mut asked = 0;
        for t in targets {
            // a browser pane's tab just closes
            if self.web.has(&t) {
                self.web.close(&t);
                killed += 1;
                continue;
            }
            let pane = self.cfg.pane_at(&t).cloned();
            let gentle = pane
                .as_ref()
                // a plain shell ignores Ctrl+C at its prompt: no point waiting for it
                .is_some_and(|p| p.startup.stop_signal != StopSignal::Kill && !p.is_plain_shell());
            match self.sessions.get(&t) {
                Some(sess) if !sess.exited() && gentle => {
                    sess.write(vec![0x03]);
                    let agent = pane.as_ref().is_some_and(|p| p.agent.is_some());
                    let wait = pane
                        .and_then(|p| util::parse_duration(&p.startup.stop_timeout).ok())
                        .unwrap_or(Duration::from_secs(10));
                    if agent {
                        self.pending_nudges
                            .push((t.clone(), Instant::now() + Duration::from_secs(1)));
                    }
                    self.pending_kills.push((t, Instant::now() + wait));
                    asked += 1;
                }
                _ => {
                    if let Some(l) = &mut self.live {
                        killed += l.stop(&t);
                    }
                }
            }
        }
        if asked > 0 {
            self.note(
                format!("asked {asked} pane(s) of {target} to stop (Ctrl+C)"),
                false,
            );
        } else {
            self.note(format!("stopped {target} ({killed} process(es))"), false);
        }
        self.scan(true);
    }

    /// Force-kill embedded panes that ignored Ctrl+C; write ready markers; take CLI requests.
    fn tick_sessions(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = self
            .pending_kills
            .iter()
            .filter(|(_, at)| *at <= now)
            .map(|(t, _)| t.clone())
            .collect();
        self.pending_kills.retain(|(_, at)| *at > now);
        for t in due {
            if self.sessions.get(&t).is_some_and(|s| !s.exited()) {
                if let Some(l) = &mut self.live {
                    l.stop(&t);
                }
                self.note(format!("{t} didn't stop after Ctrl+C: closed it"), false);
            }
        }
        let nudge: Vec<String> = self
            .pending_nudges
            .iter()
            .filter(|(_, at)| *at <= now)
            .map(|(t, _)| t.clone())
            .collect();
        self.pending_nudges.retain(|(_, at)| *at > now);
        for t in nudge {
            if let Some(s) = self.sessions.get(&t).filter(|s| !s.exited()) {
                s.write(vec![0x03]);
            }
        }
        if self.last_ready_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_ready_check = Instant::now();
        let Some(h) = self.home.clone() else { return };
        let mut bad: Vec<String> = Vec::new();
        for (t, sess) in &self.sessions {
            if self.ready_marked.contains(t) {
                continue;
            }
            let Some(pat) = self
                .cfg
                .pane_at(t)
                .and_then(|p| p.startup.ready.as_ref())
                .and_then(|r| r.output.clone())
            else {
                continue;
            };
            // made once per pattern (it was made again every second); a bad one is said once
            let re = self
                .ready_re
                .borrow_mut()
                .entry(pat.clone())
                .or_insert_with(|| match regex::Regex::new(&pat) {
                    Ok(r) => Some(r),
                    Err(e) => {
                        bad.push(format!(
                            "{t}: its ready pattern isn't valid ({e}): it never counts as ready"
                        ));
                        None
                    }
                })
                .clone();
            let Some(re) = re else {
                continue;
            };
            if re.is_match(&sess.recent_text(300)) {
                let _ = std::fs::create_dir_all(h.ready_dir());
                let _ = std::fs::write(h.ready_marker(t), "ready\n");
                self.ready_marked.insert(t.clone());
            }
        }
        for b in bad {
            self.note(b, true);
        }
        for req in h.take_requests() {
            match req {
                store::Request::Start {
                    target,
                    autostart_only,
                } => self.start(&target, autostart_only),
                store::Request::Stop { target } => self.stop(&target),
                store::Request::Show { target } => self.open_editor_for(&target),
                store::Request::BrowserOpen {
                    space,
                    url,
                    id,
                    show,
                } => {
                    if self.cfg.space(&space).is_some() {
                        let id = self.web.open(&space, &url, id.as_deref());
                        if show || self.tabs.get(&space).cloned().flatten().is_none() {
                            self.tabs.insert(space.clone(), Some(id.clone()));
                        }
                        self.ensure_web_pane(&id);
                        self.save_ui_state();
                    }
                }
                store::Request::BrowserClose { id } => {
                    self.web.close(&id);
                    self.save_ui_state();
                }
                store::Request::Snapshot { target, lines } => {
                    if let Some(sess) = self.sessions.get(&target) {
                        let path = h.output_snapshot(&target);
                        if let Some(d) = path.parent() {
                            let _ = std::fs::create_dir_all(d);
                        }
                        let text = sess.recent_text(lines);
                        let tmp = path.with_extension("tmp");
                        if std::fs::write(
                            &tmp,
                            text.lines()
                                .map(str::trim_end)
                                .collect::<Vec<_>>()
                                .join("\n"),
                        )
                        .is_ok()
                        {
                            let _ = std::fs::rename(&tmp, &path);
                        }
                    }
                }
            }
        }
    }

    pub fn open_folder(&mut self) {
        if let Some(h) = &self.home {
            let _ = std::process::Command::new("explorer").arg(&h.dir).spawn();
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

    /// Open a pane's folder in Explorer.
    fn open_pane_folder(&mut self, space: &str, pane: &str) {
        if let Some(dir) = self.pane_folder(space, pane) {
            let _ = std::process::Command::new("explorer").arg(dir).spawn();
        }
    }

    /// A temporary shell in a pane's folder, as a tab of its space. It runs in this window
    /// (not the background host), is not saved to the config, and ends when its tab is
    /// closed with the x or when the program closes.
    fn open_temp_console(&mut self, space: &str, pane: &str) {
        let Some(dir) = self.pane_folder(space, pane) else {
            return;
        };
        let mut argv = launch::shell_argv(&self.cfg.settings.default_shell);
        let program = std::path::PathBuf::from(argv.remove(0));
        self.temp_seq += 1;
        let tgt = format!("{space}/tmp-{}", self.temp_seq);
        match terminal::Session::spawn(&self.ctx, &tgt, &program, &argv, &dir, Default::default()) {
            Ok(sess) => {
                self.sessions.insert(tgt.clone(), sess);
                self.temp_consoles.insert(tgt.clone());
                self.tabs.insert(space.to_string(), Some(tgt));
            }
            Err(e) => self.note(format!("could not open a terminal: {e:#}"), true),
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

    /// Move `step` tabs along the selected space's tab bar (Overview, then its open consoles
    /// in pane order), wrapping around.
    /// The bar under the consoles. Left: the tab in front (what it is, its model and state;
    /// for an agent its context, tokens and cost). Right: the space's git, how many consoles
    /// run or need you, today's spending, this PC's CPU and memory.
    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        // what to measure: each console's supervisor (its programs are under it)
        self.sysstats.watch(
            self.running
                .iter()
                .map(|(t, l)| (t.clone(), l.supervisor_pid))
                .collect(),
        );
        let stats = self.sysstats.get();
        let today = usage::today_utc();
        let spend: Vec<(String, usage::Summary)> = self
            .claude_watch
            .iter()
            .filter_map(|(t, w)| w.usage(&today).map(|u| (t.clone(), u)))
            .chain(
                self.codex_watch
                    .iter()
                    .filter_map(|(t, w)| w.usage().map(|u| (t.clone(), u))),
            )
            .collect();
        let today_total: f64 = spend.iter().map(|(_, u)| u.today).sum();
        let today_tokens: u64 = spend.iter().map(|(_, u)| u.today_tokens).sum();
        let parts = self.cfg.settings.bar.clone();
        let dollars = parts.dollars;
        let sid = self.selected.clone();
        let tab = sid
            .as_ref()
            .and_then(|s| self.tabs.get(s).cloned().flatten());
        let acct = sid.as_deref().and_then(|s| {
            let pane = tab
                .as_deref()
                .and_then(|t| t.split_once('/').map(|(_, p)| p.to_string()));
            self.account_of(s, pane.as_deref())
        });
        let small = |t: String| RichText::new(t).size(theme::fs(12.5)).color(theme::muted());
        let strong = |t: String| RichText::new(t).size(theme::fs(12.5)).color(theme::text());
        let pane_of = |t: &str| self.cfg.pane_at(t).cloned();
        let agent_front = tab
            .as_ref()
            .is_some_and(|t| spend.iter().any(|(k, _)| k == t));
        // the spending list the cost chip shows on hover, costliest first
        let mut spend_rows: Vec<SpendRow> = spend
            .iter()
            .map(|(t, u)| {
                let pane = pane_of(t);
                let space = self
                    .cfg
                    .space_of(t)
                    .map(|s| s.display_name().to_string())
                    .unwrap_or_default();
                let name = pane
                    .as_ref()
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(t));
                let (cost, free) = match (u.local, u.cost) {
                    (true, _) => ("free".to_string(), true),
                    (false, Some(c)) if dollars => (usage::dollars(c), false),
                    _ if !u.plan.is_empty() => (plan_text(&u.plan), false),
                    _ => (format!("{} tokens", usage::tokens(u.today_tokens)), false),
                };
                SpendRow {
                    glyph: pane
                        .as_ref()
                        .map(chrome::Glyph::of)
                        .unwrap_or(chrome::Glyph::Claude),
                    name: format!("{space} › {name}"),
                    model: u.model.clone(),
                    tokens: usage::tokens(u.tokens),
                    cost,
                    free,
                    sort: u.cost.unwrap_or(0.0),
                }
            })
            .collect();
        spend_rows.sort_by(|a, b| {
            b.sort
                .partial_cmp(&a.sort)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let today_text = if dollars {
            usage::dollars(today_total)
        } else {
            format!("{} tokens", usage::tokens(today_tokens))
        };
        // the Context meter's place and the tab's plan limits, for the card above it
        // the meter was clicked: (what it showed, what comes next)
        let mut meter_click: Option<(String, String)> = None;
        let mut chip_click: Option<(String, String)> = None;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            // the right side first: the left side gets the room that is left, never more
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if stats.mem_total > 0 && parts.load {
                    ui.label(small(format!(
                        "CPU {:.0}% · RAM {:.1}/{:.1} GB",
                        stats.cpu,
                        stats.mem_used as f64 / GIB,
                        stats.mem_total as f64 / GIB
                    )))
                    .on_hover_ui(|ui| {
                        sysstats::sparkline(ui, &stats.history, stats.mem_total, "This PC");
                    });
                }
                // with an agent in front, today's total is in its cost chip
                if agent_front {
                } else if parts.today && dollars && today_total > 0.0 {
                    ui.label(strong(format!("Today {}", usage::dollars(today_total))))
                        .on_hover_text("What the agents cost today (estimated from list prices)");
                } else if parts.today && today_tokens > 0 {
                    ui.label(strong(format!(
                        "Today {} tokens",
                        usage::tokens(today_tokens)
                    )))
                    .on_hover_text("Tokens the agents used today");
                }
                if let Some((branch, c)) = sid
                    .as_ref()
                    .filter(|_| parts.git)
                    .and_then(|s| self.tasks.working(s))
                {
                    if c.files > 0 {
                        // right to left: the removed count first
                        if c.removed > 0 {
                            ui.label(
                                RichText::new(format!("−{}", c.removed))
                                    .size(theme::fs(12.5))
                                    .color(theme::failed()),
                            );
                        }
                        if c.added > 0 {
                            ui.label(
                                RichText::new(format!("+{}", c.added))
                                    .size(theme::fs(12.5))
                                    .color(theme::running()),
                            );
                        }
                        ui.label(small(format!("{} changed", c.files)));
                    }
                    ui.label(
                        RichText::new(branch)
                            .size(theme::fs(12.5))
                            .color(theme::accent()),
                    );
                }
                if let Some((l, _)) = &acct {
                    account_chip(ui, l);
                }
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let room = ui.max_rect().intersect(ui.clip_rect());
                    ui.set_clip_rect(room);
                    ui.add_space(f32::from(theme::m(14.0)));
                    match &tab {
                        // a browser tab: the page's title and address
                        Some(t) if self.web.has(t) => {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            chrome::paint_glyph(ui.painter(), r.center(), 15.0, chrome::Glyph::Web);
                            if let Some(w) = self.web.tabs.get(t) {
                                fit_label(ui, strong(w.label()));
                                fit_label(ui, small(w.url.clone()));
                            }
                        }
                        Some(t) => {
                            let pane = pane_of(t);
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            chrome::paint_glyph(
                                ui.painter(),
                                r.center(),
                                15.0,
                                pane.as_ref()
                                    .map(chrome::Glyph::of)
                                    .unwrap_or(chrome::Glyph::Shell),
                            );
                            let name = pane
                                .as_ref()
                                .map(|p| p.display_name().to_string())
                                .unwrap_or_else(|| tab_fallback(t));
                            fit_label(ui, strong(name));
                            let u = spend.iter().find(|(k, _)| k == t).map(|(_, u)| u.clone());
                            // room kept for the price chip: the model and the state go first
                            let keep = u
                                .as_ref()
                                .map(|u| {
                                    let chips = cost_items(u, dollars, today_total, today_tokens);
                                    let texts: Vec<&str> =
                                        chips.iter().map(|(_, t)| t.as_str()).collect();
                                    cost_chip_width(ui, &texts) + 20.0 // and the separator
                                })
                                .unwrap_or(0.0);
                            if let Some(u) = &u {
                                if ui.available_width() > keep + 160.0 {
                                    fit_label(ui, small(u.model.clone()));
                                }
                            }
                            let sess = self.sessions.get(t);
                            let (word, col) = if self.attention.contains_key(t) {
                                ("needs you".to_string(), theme::waiting())
                            } else if self.link_down.contains(t) {
                                ("reconnecting".to_string(), theme::waiting())
                            } else if sess.is_some_and(|s| s.exited()) {
                                ("ended".to_string(), theme::muted())
                            } else {
                                match self.work.get(t) {
                                    Some(Work::Busy) => ("working".to_string(), theme::waiting()),
                                    Some(Work::Done(_)) => ("done".to_string(), theme::running()),
                                    None => match sess.map(|s| s.activity.idle_for()) {
                                        Some(q) if q >= Duration::from_secs(2) => {
                                            (format!("quiet {}", short_age(q)), theme::muted())
                                        }
                                        Some(_) => ("printing".to_string(), theme::running()),
                                        None => (String::new(), theme::muted()),
                                    },
                                }
                            };
                            if !word.is_empty() && ui.available_width() > keep + 80.0 {
                                fit_label(ui, RichText::new(word).size(theme::fs(12.5)).color(col));
                            }
                            if let Some(u) = u.as_ref().filter(|_| ui.available_width() >= keep) {
                                fit_label(ui, RichText::new("|").color(theme::hover()));
                                // most useful first: what doesn't fit is left out from the end
                                // this session or today, a click rolls to the other; hover lists
                                // every agent
                                let chips = cost_items(u, dollars, today_total, today_tokens);
                                let cur = chips
                                    .iter()
                                    .position(|(k, _)| *k == parts.cost)
                                    .unwrap_or(0);
                                let from = self.chip_roll.as_ref().and_then(|(k, at)| {
                                    let t = at.elapsed().as_secs_f32() / METER_ROLL;
                                    (t < 1.0)
                                        .then(|| chips.iter().find(|(c, _)| c == k))
                                        .flatten()
                                        .map(|(_, text)| (text.as_str(), t))
                                });
                                let texts: Vec<&str> =
                                    chips.iter().map(|(_, t)| t.as_str()).collect();
                                let r = cost_chip(ui, &chips[cur].1, from, &texts);
                                if r.as_ref().is_some_and(|r| r.clicked()) && chips.len() > 1 {
                                    chip_click = Some((
                                        chips[cur].0.to_string(),
                                        chips[(cur + 1) % chips.len()].0.to_string(),
                                    ));
                                }
                                if let Some(r) = r {
                                    r.on_hover_ui(|ui| {
                                        spending_card(ui, &spend_rows, &today_text, dollars)
                                    });
                                }
                                let mut price: Vec<(&str, String)> = match u.cost {
                                    Some(c) if dollars && !u.local => vec![
                                        ("This session", usage::dollars(c)),
                                        ("Today, all agents", usage::dollars(today_total)),
                                    ],
                                    _ => vec![
                                        (
                                            "This session",
                                            format!("{} tokens", usage::tokens(u.tokens)),
                                        ),
                                        (
                                            "Today, all agents",
                                            format!("{} tokens", usage::tokens(today_tokens)),
                                        ),
                                    ],
                                };
                                // the tokens are in the meter's card, not on the bar
                                // (with dollars off the rows below are tokens already)
                                if parts.tokens && dollars && u.cost.is_some() && !u.local {
                                    price.insert(
                                        0,
                                        (
                                            "Tokens this session",
                                            format!(
                                                "{} · {:.0}% cached",
                                                usage::tokens(u.tokens),
                                                u.cached * 100.0
                                            ),
                                        ),
                                    );
                                }
                                // one meter: the plan's 5-hour window, its week, or the context;
                                // a click rolls it to the next, hovering shows them all
                                if (parts.context || parts.plan) && ui.available_width() > 150.0 {
                                    let items = meter_items(u, parts.context, parts.plan);
                                    if !items.is_empty() {
                                        let cur = items
                                            .iter()
                                            .position(|i| i.key == parts.meter)
                                            .unwrap_or(0);
                                        let from = self.meter_roll.as_ref().and_then(|(k, at)| {
                                            let t = at.elapsed().as_secs_f32() / METER_ROLL;
                                            (t < 1.0)
                                                .then(|| items.iter().find(|i| &i.key == k))
                                                .flatten()
                                                .map(|i| (i, t))
                                        });
                                        fit_label(ui, RichText::new("|").color(theme::hover()));
                                        let r = meter_widget(ui, &items[cur], from);
                                        if r.clicked() && items.len() > 1 {
                                            meter_click = Some((
                                                items[cur].key.clone(),
                                                items[(cur + 1) % items.len()].key.clone(),
                                            ));
                                        }
                                        r.on_hover_ui(|ui| meter_card(ui, &items, &price));
                                    }
                                }
                            } else if let Some((cpu, mem)) = stats.per.get(t).filter(|_| parts.load)
                            {
                                fit_label(ui, RichText::new("|").color(theme::hover()));
                                let h = stats.per_history.get(t).cloned().unwrap_or_default();
                                let r = fit_label(
                                    ui,
                                    small(format!("CPU {:.0}% · {}", cpu, sysstats::bytes(*mem))),
                                );
                                if let Some(r) = r {
                                    r.on_hover_ui(|ui| {
                                        sysstats::sparkline(ui, &h, 0, "This console's programs");
                                    });
                                }
                            }
                        }
                        None => {
                            if let Some(s) = sid.as_ref().and_then(|s| self.cfg.space(s)) {
                                fit_label(ui, strong(s.display_name().to_string()));
                                let prefix = format!("{}/", s.id);
                                let live = self
                                    .running
                                    .keys()
                                    .filter(|k| k.starts_with(&prefix))
                                    .count();
                                fit_label(
                                    ui,
                                    small(format!("{} panes · {live} running", s.panes.len())),
                                );
                                let mine = spend.iter().filter(|(k, _)| k.starts_with(&prefix));
                                let (cost, toks): (f64, u64) = mine
                                    .fold((0.0, 0), |(c, n), (_, u)| {
                                        (c + u.today, n + u.today_tokens)
                                    });
                                if parts.today && dollars && cost > 0.0 {
                                    fit_label(
                                        ui,
                                        small(format!("agents today {}", usage::dollars(cost))),
                                    );
                                } else if parts.today && toks > 0 {
                                    fit_label(
                                        ui,
                                        small(format!(
                                            "agents today {} tokens",
                                            usage::tokens(toks)
                                        )),
                                    );
                                }
                            }
                        }
                    }
                });
            });
        });
        if let Some((from, next)) = chip_click {
            self.chip_roll = Some((from, Instant::now()));
            self.edit(|c| c.settings.bar.cost = next);
        }
        if self
            .chip_roll
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < METER_ROLL)
        {
            ui.ctx().request_repaint();
        }
        if let Some((from, next)) = meter_click {
            self.meter_roll = Some((from, Instant::now()));
            self.edit(|c| c.settings.bar.meter = next);
        }
        if self
            .meter_roll
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() < METER_ROLL)
        {
            ui.ctx().request_repaint();
        }
    }

    /// The small "Rename" box of a tab: the pane's name (empty = its id).
    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((t, mut name, focus)) = self.renaming.take() else {
            return;
        };
        let mut done: Option<bool> = None;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-rename"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(RichText::new("Rename tab").size(theme::fs(17.0)).strong());
                ui.add_space(8.0);
                let field = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text(t.split_once('/').map(|x| x.1).unwrap_or_default())
                        .desired_width(f32::INFINITY),
                );
                if focus {
                    field.request_focus();
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    done = Some(true);
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Rename").strong())
                            .fill(theme::darken(theme::accent())),
                        Some(crate::theme::accent()),
                    )
                    .clicked()
                    {
                        done = Some(true);
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        done = Some(false);
                    }
                });
            });
        if resp.should_close() && done.is_none() {
            done = Some(false);
        }
        match done {
            None => self.renaming = Some((t, name, false)),
            Some(false) => {}
            Some(true) => {
                if let Some((sid, pid)) = t.split_once('/') {
                    let (sid, pid) = (sid.to_string(), pid.to_string());
                    let name = name.trim().to_string();
                    self.edit(|c| {
                        if let Some(p) = c
                            .space_mut(&sid)
                            .and_then(|s| s.panes.iter_mut().find(|p| p.id == pid))
                        {
                            p.name = (!name.is_empty() && name != pid).then_some(name);
                        }
                    });
                }
            }
        }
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

    /// Move the shown tab of this space one place left (-1) or right (1) among the open ones.
    fn move_tab(&mut self, step: i32) {
        let Some(sid) = self.selected.clone() else {
            return;
        };
        let Some(cur) = self.tabs.get(&sid).cloned().flatten() else {
            return;
        };
        let Some(space) = self.cfg.space(&sid) else {
            return;
        };
        let open: Vec<usize> = space
            .panes
            .iter()
            .enumerate()
            .filter(|(_, p)| self.sessions.contains_key(&format!("{sid}/{}", p.id)))
            .map(|(i, _)| i)
            .collect();
        let pid = cur
            .split_once('/')
            .map(|x| x.1)
            .unwrap_or_default()
            .to_string();
        let Some(me) = space.panes.iter().position(|p| p.id == pid) else {
            return;
        };
        let Some(k) = open.iter().position(|i| *i == me) else {
            return;
        };
        let j = k as i32 + step;
        if j < 0 || j as usize >= open.len() {
            return;
        }
        self.move_pane_to(&sid, &pid, open[j as usize]);
    }

    fn cycle_tab(&mut self, step: i32) {
        let Some(sid) = self.selected.clone() else {
            return;
        };
        let Some(space) = self.cfg.space(&sid) else {
            return;
        };
        let mut order: Vec<Option<String>> = vec![None];
        for p in &space.panes {
            let t = format!("{sid}/{}", p.id);
            if self.sessions.contains_key(&t) {
                order.push(Some(t));
            }
        }
        // consoles of panes no longer in the config come last, like on the tab bar
        for t in self.sessions.keys() {
            if t.starts_with(&format!("{sid}/")) && !order.contains(&Some(t.clone())) {
                order.push(Some(t.clone()));
            }
        }
        let cur = self.tabs.get(&sid).cloned().flatten();
        let at = order.iter().position(|o| *o == cur).unwrap_or(0) as i32;
        let n = order.len() as i32;
        let next = order[((at + step).rem_euclid(n)) as usize].clone();
        if let Some(t) = &next {
            if let Some(s) = self.sessions.get_mut(t) {
                s.want_focus = true;
            }
        }
        self.tabs.insert(sid, next);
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

    /// A phone connected to the phone page (the host says so in `state/phone-seen.json`): a
    /// Windows notification. Over the internet address it comes with a warning, so a use you
    /// didn't make is noticed. Checked every few seconds.
    fn watch_public_phone(&mut self, ctx: &egui::Context) {
        if self
            .public_seen
            .1
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        self.public_seen.1 = Some(Instant::now());
        let Some(h) = &self.home else { return };
        let Some(v) = std::fs::read_to_string(agentdeck_core::phone::phone_seen_path(&h.dir))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            return;
        };
        let at = v["at"].as_u64().unwrap_or(0);
        if self.public_seen.0 == 0 {
            // what was there when the window opened is old news
            self.public_seen.0 = at.max(1);
            return;
        }
        if at <= self.public_seen.0 {
            return;
        }
        self.public_seen.0 = at;
        let name = v["name"].as_str().unwrap_or("A phone").to_string();
        let (title, body) = match v["via"].as_str().unwrap_or("") {
            "public" => (
                format!("{name} used the phone page over the internet"),
                "Not you? Turn the internet address off in Settings → Phone and revoke that phone.",
            ),
            "tailscale" => (format!("{name} connected (Tailscale)"), "The phone page"),
            _ => (format!("{name} connected (Wi-Fi)"), "The phone page"),
        };
        if notify::paused() && v["via"].as_str() != Some("public") {
            return;
        }
        let _ = self.tray.toast(ctx, self.hwnd, "", &title, body);
    }

    /// Notice consoles that want the user: an agent that finished working, a bell, a crash
    /// or an end, a server that became ready. Badge the tab and space; when the window is
    /// in the background also flash the taskbar and show a Windows notification.
    fn watch_attention(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| {
            let v = i.viewport();
            v.focused.unwrap_or(true) && !v.minimized.unwrap_or(false)
        });
        let visible = self.visible_consoles();
        let now = Instant::now();
        let scan_crashes = self.last_crash_scan.elapsed() > Duration::from_secs(1);
        if scan_crashes {
            self.last_crash_scan = now;
        }
        let mut raised: Vec<(String, String, bool)> = Vec::new(); // (target, what, notify)
        for (t, sess) in &self.sessions {
            let Some((space, pane)) = t
                .split_once('/')
                .and_then(|(s, p)| self.cfg.space(s).and_then(|sp| sp.pane(p).map(|p| (sp, p))))
            else {
                continue;
            };
            let _ = space;
            let is_agent = pane.agent.is_some() || pane.kind == PaneKind::Agent;
            let wants = |n: &str| pane.startup.notify.iter().any(|x| x == n);
            let act = &sess.activity;
            let bell = act.bell.swap(false, std::sync::atomic::Ordering::Relaxed);
            // picked up again a moment ago: what its screen says now was there before (its output
            // is being replayed): an end, an agent's bell after a reply, its notifications and
            // status are old, not news, for consoles and agents alike
            if self.quiet_until.get(t).is_some_and(|u| now < *u) {
                if sess.exited() || crash_code(sess).is_some() {
                    self.exit_seen.insert(t.clone());
                    self.crash_seen.insert(t.clone());
                }
                let act = &sess.activity;
                act.bell.store(false, std::sync::atomic::Ordering::Relaxed);
                act.status_new
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                if let Ok(mut n) = act.notes.lock() {
                    n.clear();
                }
                continue;
            }
            if sess.exited() {
                if self.exit_seen.insert(t.clone()) {
                    // it ended on "Press Enter to close this tab" (even if Enter came before
                    // the next look at its screen): the tab closes, as it said
                    if crash_code(sess).is_some() {
                        self.crash_seen.insert(t.clone());
                    }
                    match act.exit_code() {
                        Some(c) if c != 0 => raised.push((
                            t.clone(),
                            format!("stopped with an error ({c})"),
                            wants("crash") || is_agent,
                        )),
                        _ => raised.push((t.clone(), "finished".into(), wants("exit") || is_agent)),
                    }
                }
                continue;
            }
            // a supervised pane that failed keeps its console open with this line
            if scan_crashes
                && !self.crash_seen.contains(t)
                && act.idle_for() > Duration::from_millis(300)
            {
                if let Some(code) = crash_code(sess) {
                    self.crash_seen.insert(t.clone());
                    raised.push((
                        t.clone(),
                        format!("stopped with an error ({})", code.trim()),
                        wants("crash") || is_agent,
                    ));
                }
            }
            // how long the agent has been at it, for its bell (Claude Code rings it after
            // every reply)
            if is_agent && act.idle_for() < Duration::from_millis(1500) {
                self.bell_busy.entry(t.clone()).or_insert(now);
            }
            if bell {
                if is_agent {
                    // a reply is done: worth a Windows notification only after a long one,
                    // a short one gets the badge and the taskbar flash
                    let worked = self
                        .bell_busy
                        .remove(t)
                        .map(|since| now.saturating_duration_since(since));
                    let long = worked.is_some_and(|w| w >= AGENT_TOAST_AFTER);
                    raised.push((t.clone(), "is done".into(), long));
                } else {
                    raised.push((t.clone(), "needs you".into(), true));
                }
            }
            // the program says it itself (OSC 7501): blocked = needs you
            if act
                .status_new
                .swap(false, std::sync::atomic::Ordering::Relaxed)
                && act.status.lock().ok().and_then(|s| *s) == Some(osc_notify::State::Blocked)
            {
                raised.push((t.clone(), "needs you".into(), true));
            }
            // the program's own message (OSC 9 / 777), e.g. Claude Code's notifications
            let notes: Vec<_> = act
                .notes
                .lock()
                .map(|mut n| n.drain(..).collect())
                .unwrap_or_default();
            for (title, body) in notes {
                let msg = match (title.is_empty(), body.is_empty()) {
                    (true, _) => body,
                    (false, true) => title,
                    (false, false) => format!("{title}: {body}"),
                };
                raised.push((t.clone(), format!("· {msg}"), true));
            }
            // guessing from the output: only for agents that don't say it themselves (bell /
            // OSC 9), and only once per thing you asked (input since the last time)
            let asked_since = self
                .agent_notified
                .get(t)
                .is_none_or(|at| act.input_after(*at));
            let signals = act.signals.load(std::sync::atomic::Ordering::Relaxed);
            if is_agent && !signals && asked_since {
                // working = printing (spinners, output); quiet for a few seconds after a
                // real stretch of work = done, waiting for the next prompt
                let idle = act.idle_for();
                if idle < Duration::from_millis(1500) {
                    self.agent_busy.entry(t.clone()).or_insert(now);
                } else if idle > Duration::from_secs(4) {
                    if let Some(since) = self.agent_busy.remove(t) {
                        let worked = now.saturating_duration_since(since).saturating_sub(idle);
                        if worked >= Duration::from_secs(3) && !bell {
                            raised.push((
                                t.clone(),
                                "is waiting for you".into(),
                                worked >= AGENT_TOAST_AFTER,
                            ));
                            self.agent_notified.insert(t.clone(), act.now());
                        }
                    }
                }
            }
            if self.ready_marked.contains(t) && self.ready_seen.insert(t.clone()) && wants("ready")
            {
                raised.push((t.clone(), "is ready".into(), true));
            }
        }
        self.agent_busy.retain(|t, _| self.sessions.contains_key(t));
        self.agent_notified
            .retain(|t, _| self.sessions.contains_key(t));
        self.attention.retain(|t, _| self.sessions.contains_key(t));
        if focused {
            for t in &visible {
                self.attention.remove(t);
            }
        }
        self.bell_busy.retain(|t, _| self.sessions.contains_key(t));
        for (t, what, toast) in raised {
            if focused && visible.contains(&t) {
                continue; // they are looking at it
            }
            // being closed or stopped by the user: its end is no news
            if self.close_when_done.contains(&t) || self.pending_kills.iter().any(|(k, _)| *k == t)
            {
                continue;
            }
            // for the inbox's "Recent": the last 30 things consoles wanted
            let name = self
                .cfg
                .pane_at(&t)
                .map(|p| p.display_name().to_string())
                .unwrap_or_else(|| tab_fallback(&t));
            self.history.push_front((
                t.clone(),
                name,
                what.trim_start_matches("· ").to_string(),
                now,
            ));
            self.history.truncate(30);
            // already waiting for a look: no new notification until it gets one
            let again = self.attention.contains_key(&t);
            self.attention.insert(t.clone(), what.clone());
            if !again && !focused && !notify::paused() {
                notify::flash(self.hwnd);
                if toast {
                    let (sp, name) = t
                        .split_once('/')
                        .and_then(|(s, p)| self.cfg.space(s).map(|sp| (sp, sp.pane(p))))
                        .map(|(sp, p)| {
                            (
                                sp.display_name().to_string(),
                                p.map(|p| p.display_name().to_string())
                                    .unwrap_or_else(|| tab_fallback(&t)),
                            )
                        })
                        .unwrap_or_else(|| (String::new(), t.clone()));
                    let title = format!("{name} {what}");
                    let shown = self.tray.toast(ctx, self.hwnd, &t, &title, &sp);
                    // and to the phones that turned notifications on (in the background: it
                    // goes over the network)
                    if let Some(h) = &self.home {
                        let (home, title, sp, t) =
                            (h.dir.clone(), title.clone(), sp.clone(), t.clone());
                        std::thread::spawn(move || {
                            let msg = agentdeck_core::push::Message {
                                title: &title,
                                body: &sp,
                                target: &t,
                            };
                            agentdeck_core::push::send(&home, &msg, None);
                        });
                    }
                    if let Some(h) = &self.home {
                        agentdeck_core::log::write(
                            &h.dir,
                            "window",
                            &if shown {
                                format!("notification: {title}")
                            } else {
                                format!("could not show a notification: {title}")
                            },
                        );
                    }
                }
            }
        }
        if !self.agent_busy.is_empty() {
            // keep checking while agents work, even when nothing repaints
            ctx.request_repaint_after(Duration::from_millis(700));
        } else if self.sessions.values().any(|s| !s.exited()) {
            // a quiet console can still have failed (or an agent gone idle): look again soon
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn state_of(&self, target: &str) -> Option<State> {
        self.running.get(target).map(|l| l.state).or_else(|| {
            (self.temp_consoles.contains(target) || self.web.has(target)).then_some(State::Running)
        })
    }

    /// Every browser tab is a pane of its space: a tab opened another way (an agent, a link to a
    /// new window, an older AgentDeck) gets a browser pane named like the tab, at its page.
    fn ensure_web_pane(&mut self, target: &str) {
        let Some((sid, pid)) = target.split_once('/') else {
            return;
        };
        if self.cfg.space(sid).is_none_or(|s| s.pane(pid).is_some()) {
            return;
        }
        let url = self
            .web
            .tabs
            .get(target)
            .map(|w| w.url.clone())
            .unwrap_or_else(|| "about:blank".into());
        let (sid, pid) = (sid.to_string(), pid.to_string());
        self.edit(|c| {
            if let Some(s) = c.space_mut(&sid) {
                s.panes.push(agentdeck_core::Pane {
                    id: pid.clone(),
                    kind: PaneKind::Web,
                    url: Some(url.clone()),
                    ..agentdeck_core::Pane::default()
                });
            }
        });
    }

    /// + > Browser tab: a browser pane in the space's config, its tab open in front.
    fn new_web_pane(&mut self, sid: &str) {
        let mut c = self.cfg.clone();
        let Some(space) = c.space_mut(sid) else {
            return;
        };
        let id = space.add_web_pane("");
        if self.save_config(c).is_ok() {
            let target = format!("{sid}/{id}");
            self.start(&target, false);
            if let Some(w) = self.web.tabs.get_mut(&target) {
                w.focus_address();
            }
        }
    }

    // ------------------------------------------------------------ ui

    /// Open where the window was last time, and keep its place up to date in state/ui.json.
    fn remember_window(&mut self, ctx: &egui::Context) {
        if self.hwnd == 0 {
            return;
        }
        if !self.win_restored {
            self.win_restored = true;
            let saved = self
                .home
                .as_ref()
                .and_then(|h| std::fs::read_to_string(h.dir.join("state").join("ui.json")).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .map(|v| v["window"].clone());
            let view = self
                .home
                .as_ref()
                .and_then(|h| std::fs::read_to_string(h.dir.join("state").join("ui.json")).ok())
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .map(|v| v["view"].clone())
                .filter(|v| v.is_object());
            if let Some(v) = view {
                self.view_saved = v.clone();
                self.view_restore = Some(v);
                self.view_started = Instant::now();
            }
            if let Some(w) = saved.filter(|w| w.is_object()) {
                let n = |k: &str| w[k].as_i64().map(|v| v as i32);
                if let (Some(x), Some(y), Some(wd), Some(ht)) = (n("x"), n("y"), n("w"), n("h")) {
                    let r = [x, y, wd.max(400), ht.max(300)];
                    // only where a screen still is; else the default place stays
                    if chrome::on_a_screen(r) && chrome::place_window(r) {
                        self.win_rect = Some(r);
                    }
                    if w["maximized"].as_bool() == Some(true) && self.win_rect.is_some() {
                        self.win_max = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                    }
                }
            }
            return;
        }
        let maxed = chrome::maximized(ctx);
        let mut changed = self.restore_view(ctx);
        if maxed != self.win_max {
            self.win_max = maxed;
            changed = true;
        }
        // a maximized window keeps the rectangle it will go back to
        if !maxed {
            if let Some(r) = chrome::window_rect() {
                if self.win_rect != Some(r) {
                    self.win_rect = Some(r);
                    changed = true;
                }
            }
        }
        if changed {
            self.win_changed = Some(Instant::now());
        }
        if let Some(at) = self.win_changed {
            if at.elapsed() >= Duration::from_secs(1) {
                self.win_changed = None;
                self.save_ui_state();
            } else {
                ctx.request_repaint_after(Duration::from_millis(1100) - at.elapsed());
            }
        }
    }

    /// What is in front now, to be written to state/ui.json: the space, the tab of each space
    /// that has an open console, and the splits.
    fn view_now(&self) -> serde_json::Value {
        let tabs: std::collections::BTreeMap<&String, &String> = self
            .tabs
            .iter()
            .filter_map(|(s, t)| {
                t.as_ref()
                    .filter(|t| self.sessions.contains_key(*t) || self.web.has(t))
                    .map(|t| (s, t))
            })
            .collect();
        let splits: std::collections::BTreeMap<&String, &split::Layout> = self
            .splits
            .iter()
            .filter(|(_, l)| l.iter().flatten().all(|t| self.sessions.contains_key(t)))
            .collect();
        serde_json::json!({ "selected": self.selected, "tabs": tabs, "splits": splits })
    }

    /// Put back the space, tabs and splits of last time as the consoles come back; then keep the
    /// current view written. Returns true when the saved view changed.
    fn restore_view(&mut self, ctx: &egui::Context) -> bool {
        let Some(saved) = self.view_restore.clone() else {
            let now = self.view_now();
            if now != self.view_saved {
                self.view_saved = now;
                return true;
            }
            return false;
        };
        // you took over: stop putting things back
        let touched = ctx.input(|i| {
            i.pointer.any_pressed()
                || i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
        });
        let mut waiting = false;
        if !self.view_applied.contains("selected") {
            self.view_applied.insert("selected".into());
            if let Some(s) = saved["selected"]
                .as_str()
                .filter(|s| self.cfg.space(s).is_some())
            {
                self.selected = Some(s.to_string());
            }
        }
        if let Some(tabs) = saved["tabs"].as_object() {
            for (space, t) in tabs {
                let key = format!("tab:{space}");
                let Some(t) = t.as_str() else { continue };
                if self.view_applied.contains(&key) {
                    continue;
                }
                if self.sessions.contains_key(t) || self.web.has(t) {
                    self.view_applied.insert(key);
                    if self.tabs.get(space).cloned().flatten().is_none() {
                        self.tabs.insert(space.clone(), Some(t.to_string()));
                        if self.selected.as_deref() == Some(space.as_str()) {
                            if let Some(s) = self.sessions.get_mut(t) {
                                s.want_focus = true;
                            }
                        }
                    }
                } else {
                    waiting = true;
                }
            }
        }
        if let Some(splits) = saved["splits"].as_object() {
            for (space, l) in splits {
                let key = format!("split:{space}");
                if self.view_applied.contains(&key) {
                    continue;
                }
                let layout: Option<split::Layout> = serde_json::from_value(l.clone()).ok();
                let Some(layout) = layout.filter(|l| split::count(l) >= 2) else {
                    self.view_applied.insert(key);
                    continue;
                };
                if layout
                    .iter()
                    .flatten()
                    .all(|t| self.sessions.contains_key(t))
                {
                    self.view_applied.insert(key);
                    self.splits.entry(space.clone()).or_insert(layout);
                } else {
                    waiting = true;
                }
            }
        }
        if touched || !waiting || self.view_started.elapsed() > Duration::from_secs(30) {
            self.view_restore = None;
            self.view_saved = self.view_now();
            return true;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        false
    }

    /// The account a space (or one of its panes) runs as, when it has one of its own, and a note
    /// when the repo belongs to another GitHub account. Kept 20 seconds.
    /// The config was replaced: what was worked out from it (the account of a space or pane, the
    /// repo note) is looked at again.
    fn config_changed(&mut self) {
        self.acct_cache.clear();
        if let Ok(mut n) = self.mismatch.lock() {
            n.clear();
        }
        // panes that are gone (deleted, renamed, moved, their space removed, by anyone): what
        // the window kept about them goes too, or a new pane with the same name inherits it
        let mut known: BTreeSet<String> = BTreeSet::new();
        known.extend(self.claude_ids.keys().cloned());
        known.extend(self.font_zoom.keys().cloned());
        known.extend(self.resume_next.keys().cloned());
        known.extend(self.card_h.keys().cloned());
        known.extend(self.attention.keys().cloned());
        known.extend(self.work.keys().cloned());
        known.extend(self.exit_seen.iter().cloned());
        known.extend(self.crash_seen.iter().cloned());
        let gone: Vec<String> = known
            .into_iter()
            .filter(|t| {
                self.cfg.pane_at(t).is_none() && !self.sessions.contains_key(t) && !self.web.has(t)
            })
            .collect();
        for t in gone {
            self.forget_pane(&t);
        }
    }

    /// A console's run ended (its tab closed): what the window noted about that run.
    fn forget_run(&mut self, t: &str) {
        self.attention.remove(t);
        self.agent_busy.remove(t);
        self.bell_busy.remove(t);
        self.agent_notified.remove(t);
        self.exit_seen.remove(t);
        self.ready_seen.remove(t);
        self.crash_seen.remove(t);
        self.quiet_until.remove(t);
        self.work.remove(t);
        self.work_since.remove(t);
        self.ended_at.remove(t);
        self.link_down.remove(t);
        self.ready_marked.remove(t);
        self.console_started.remove(t);
        self.claude_watch.remove(t);
        self.codex_watch.remove(t);
        self.color_sync.remove(t);
        self.resumed.remove(t);
    }

    /// A pane is gone: its run, and what belonged to the pane (its Claude session to resume,
    /// its zoom, its card's height, where its own window was).
    fn forget_pane(&mut self, t: &str) {
        self.forget_run(t);
        self.resume_next.remove(t);
        self.font_zoom.remove(t);
        self.card_h.remove(t);
        self.popped_at.remove(t);
        if self.claude_ids.remove(t).is_some() {
            if let Some(h) = &self.home {
                write_state(
                    &h.dir,
                    "claude_sessions.json",
                    &serde_json::to_value(&self.claude_ids).unwrap_or_default(),
                );
            }
        }
    }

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
                    let explicit = agentdeck_core::accounts::profile_of(space, pane_def).is_some();
                    (
                        agentdeck_core::accounts::label(&self.cfg, space, pane_def),
                        explicit,
                    )
                });
                self.acct_cache.insert(key, (Instant::now(), v.clone()));
                v
            }
        };
        let (label, explicit) = base?;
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

    /// Make a pane in a click and start it: a terminal, Claude Code, Codex, or an SSH connection
    /// to `host`.
    fn quick_pane(&mut self, space_id: &str, item: &agentdeck_core::model::QuickItem, host: &str) {
        let mut c = self.cfg.clone();
        let Some(space) = c.space_mut(space_id) else {
            return;
        };
        let id = space.add_quick_pane(item, host);
        if self.save_config(c).is_ok() {
            let target = format!("{space_id}/{id}");
            self.start(&target, false);
            self.select(space_id);
        }
    }

    /// "This space has no git repository: create one?" The question before `git init`.
    fn init_repo_ui(&mut self, ctx: &egui::Context) {
        let Some((sid, name)) = self.init_repo_ask.clone() else {
            return;
        };
        let folder = self
            .cfg
            .space(&sid)
            .and_then(agentdeck_core::task::init_folder);
        let (mut yes, mut cancel) = (false, false);
        let resp = egui::Modal::new(egui::Id::unique("init-repo"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new("No git repository here")
                        .size(theme::fs(19.0))
                        .strong(),
                );
                ui.add_space(4.0);
                match &folder {
                    Some(f) => {
                        ui.label(
                            RichText::new(format!(
                                "{name} has no git repository, and a task is a git worktree: it needs one. Create one in this folder?"
                            ))
                            .color(theme::muted()),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new(f.display().to_string()).monospace());
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("This runs git init and makes a first empty commit. Your files are not changed.")
                                .small()
                                .color(theme::muted()),
                        );
                    }
                    None => {
                        ui.label(
                            RichText::new(format!(
                                "{name} has no project folder to make one in (a repository in your home folder would take in everything). Give the space a folder in Edit space first."
                            ))
                            .color(theme::muted()),
                        );
                    }
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if folder.is_some()
                        && crate::glass::action(
                            ui,
                            egui::Button::new(RichText::new("Create repository").strong()).fill(theme::darken(theme::accent())),
                            Some(crate::theme::accent()),
                        )
                            .clicked()
                    {
                        yes = true;
                    }
                    if ui.button(if folder.is_some() { "Cancel" } else { "OK" }).clicked() {
                        cancel = true;
                    }
                });
            });
        if resp.should_close() {
            cancel = true;
        }
        if yes {
            self.init_repo_ask = None;
            if let Some(f) = folder {
                match agentdeck_core::task::init_repo(&f) {
                    Ok(()) => {
                        // on to the New task dialog, now that there is a repository
                        self.open_new_task(&sid);
                    }
                    Err(e) => self.note(format!("{e:#}"), true),
                }
            }
        } else if cancel {
            self.init_repo_ask = None;
        }
    }

    /// The confirmation of "Delete pane…": what it removes, and Delete or Cancel.
    fn delete_pane_ui(&mut self, ctx: &egui::Context) {
        let Some((sid, pid)) = self.delete_pane.clone() else {
            return;
        };
        let Some(space) = self.cfg.space(&sid).cloned() else {
            self.delete_pane = None;
            return;
        };
        let Some(pane) = space.pane(&pid).cloned() else {
            self.delete_pane = None;
            return;
        };
        let target = format!("{sid}/{pid}");
        let live = self.running.contains_key(&target)
            || self.sessions.get(&target).is_some_and(|s| !s.exited());
        let (mut yes, mut cancel) = (false, false);
        let resp = egui::Modal::new(egui::Id::unique("delete-pane"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(format!("Delete \u{201c}{}\u{201d}?", pane.display_name()))
                        .size(theme::fs(19.0))
                        .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "This removes the pane from {}. Its folder, its files and its git repo are not touched.",
                        space.display_name()
                    ))
                    .color(theme::muted()),
                );
                if live {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("It is running now: it is stopped and its tab closed.")
                            .color(theme::attention()),
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Delete pane").strong()).fill(theme::failed().gamma_multiply(0.55)),
                        Some(crate::theme::failed()),
                    )
                        .clicked()
                    {
                        yes = true;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        cancel = true;
                    }
                });
            });
        if resp.should_close() {
            cancel = true;
        }
        if yes {
            self.delete_pane = None;
            if live {
                self.stop(&target);
            }
            if self.sessions.contains_key(&target) {
                if self.sessions.get(&target).is_some_and(|s| s.exited()) {
                    self.close_tab(&target);
                } else {
                    self.close_when_done.insert(target.clone());
                }
            }
            let mut c = self.cfg.clone();
            if c.remove_pane(&sid, &pid) && self.save_config(c).is_ok() {
                self.note(format!("deleted pane {}", pane.display_name()), false);
            }
        } else if cancel {
            self.delete_pane = None;
        }
    }

    /// Open "Ask several agents": every running agent console, the ones of the space in front ticked.
    pub fn open_ask(&mut self) {
        let front = self.selected.clone().unwrap_or_default();
        let rows: Vec<(String, String, bool)> = self
            .sessions
            .iter()
            .filter(|(_, s)| !s.exited())
            .filter_map(|(t, _)| {
                let (sid, pid) = t.split_once('/')?;
                let space = self.cfg.space(sid)?;
                let pane = space.pane(pid)?;
                pane.agent.as_ref()?;
                Some((
                    t.clone(),
                    format!("{} · {}", space.display_name(), pane.display_name()),
                    sid == front,
                ))
            })
            .collect();
        if rows.is_empty() {
            self.note("No agent is running to ask: start some first", true);
            return;
        }
        self.ask = Some(AskDraft {
            prompt: String::new(),
            rows,
            focus: true,
        });
    }

    /// Type the prompt into every ticked agent (each as its own message, Enter included), and show
    /// them side by side when they are in one space (up to four).
    fn send_ask(&mut self, d: AskDraft) {
        let targets: Vec<String> = d
            .rows
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(t, _, _)| t.clone())
            .collect();
        let Some(home) = self.home.as_ref().map(|h| h.dir.clone()) else {
            return;
        };
        for t in &targets {
            let (home, t, text) = (home.clone(), t.clone(), d.prompt.clone());
            std::thread::spawn(move || {
                let _ = agentdeck_core::console::send(&home, &t, &text, true);
            });
        }
        // side by side when they are all in one space
        let space = targets
            .first()
            .and_then(|t| t.split_once('/').map(|(s, _)| s.to_string()));
        let same = space.as_ref().is_some_and(|s| {
            targets
                .iter()
                .all(|t| t.split_once('/').is_some_and(|(x, _)| x == s))
        });
        if let (Some(space), true) = (space, same) {
            let shown: Vec<String> = targets.iter().take(split::MAX).cloned().collect();
            if shown.len() >= 2 {
                let layout: split::Layout = if shown.len() == 2 {
                    shown.iter().map(|t| vec![t.clone()]).collect()
                } else {
                    shown.chunks(2).map(|c| c.to_vec()).collect()
                };
                self.splits.insert(space.clone(), layout);
            }
            self.selected = Some(space.clone());
            self.board_open = false;
            if let Some(first) = shown.first() {
                self.tabs.insert(space, Some(first.clone()));
            }
        }
        self.note(
            format!(
                "sent to {} agent{}{}",
                targets.len(),
                if targets.len() == 1 { "" } else { "s" },
                if targets.len() > split::MAX {
                    " (the split shows four)"
                } else {
                    ""
                }
            ),
            false,
        );
    }

    fn ask_ui(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.ask.take() else {
            return;
        };
        let mut send = false;
        let mut cancel = false;
        let resp = egui::Modal::new(egui::Id::unique("ask-many"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.label(
                    RichText::new("Ask several agents")
                        .size(theme::fs(19.0))
                        .strong(),
                );
                ui.label(
                    RichText::new("The same prompt goes to each agent you tick; their answers show side by side.")
                        .color(theme::muted()),
                );
                ui.add_space(10.0);
                let r = ui.add(
                    egui::TextEdit::multiline(&mut d.prompt)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .hint_text("What do you want to ask?"),
                );
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Agents").color(theme::muted()));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for (_, label, on) in d.rows.iter_mut() {
                        ui.checkbox(on, label.as_str());
                    }
                });
                let n = d.rows.iter().filter(|(_, _, on)| *on).count();
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let ok = n > 0 && !d.prompt.trim().is_empty();
                    if crate::glass::enabled_action(ui, ok, egui::Button::new(
                                RichText::new(format!("Send to {n} agent{}", if n == 1 { "" } else { "s" }))
                                    .strong(),
                            )
                            .fill(theme::darken(theme::accent())), Some(crate::theme::accent()))
                        .clicked()
                    {
                        send = true;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        cancel = true;
                    }
                });
            });
        if resp.should_close() {
            cancel = true;
        }
        if send {
            self.send_ask(d);
        } else if !cancel {
            self.ask = Some(d);
        }
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar_slim = !self.sidebar_slim;
        self.save_ui_state();
    }

    /// state/ui.json: what the window remembers between runs (slim sidebar, views, the Git
    /// view's choices, the window's place, browser tabs, the version whose "what's new" was
    /// shown…).
    fn save_ui_state(&self) {
        if let Some(h) = &self.home {
            let dir = h.dir.join("state");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join("ui.json");
            // what isn't known yet (the window's place and view are read on the first frame)
            // keeps what was saved, not null
            let before: serde_json::Value = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            let mut v = serde_json::json!({
                "sidebar_slim": self.sidebar_slim,
                "panes_view": match self.panes_view { PanesView::Board => "board", PanesView::Git => "git", PanesView::Cards => "cards" },
                "git_tab": self.git.tab_name(),
                "git_lanes": self.git.lanes_name(),
                "git_split": self.git.split(),
                "seen_version": agentdeck_core::update::CURRENT,
                "notifications_paused": notify::paused(),
                "tasks_hidden": self.tasks_hidden,
                "web_tabs": self.web.saved(),
                "view": self.view_saved,
                "window": self.win_rect.map(|r| serde_json::json!({
                    "x": r[0], "y": r[1], "w": r[2], "h": r[3], "maximized": self.win_max
                })),
            });
            if v["window"].is_null() {
                v["window"] = before["window"].clone();
            }
            if v["view"].is_null() {
                v["view"] = before["view"].clone();
            }
            // written whole or not at all: a crash halfway would lose every setting in it
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, v.to_string()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// Collapsed sidebar (like herdr): toggle, "+", then one colored square per space.
    fn sidebar_rail(&mut self, ui: &mut egui::Ui) {
        // bottom: what runs + the settings menu, like the full sidebar's footer
        let mut menu = None;
        egui::Panel::bottom("rail-footer")
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    let running = self.running_count();
                    ui.label(
                        RichText::new(format!("● {running}"))
                            .small()
                            .color(if running > 0 {
                                theme::running()
                            } else {
                                theme::muted()
                            }),
                    )
                    .on_hover_text(format!("{running} running"));
                    ui.add_space(4.0);
                    menu = self.gear_menu(ui);
                    // beside the strip, level with its bottom
                    let r = ui.min_rect();
                    self.update_popover(ui.ctx(), egui::pos2(r.right() + 10.0, r.bottom()));
                });
            });
        self.handle_menu(ui.ctx(), menu);
        // the expand button lives in the top bar; the strip starts with "+"
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            let (rect, plus) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
            crate::glass::icon(ui, rect, &plus, 6.0);
            let col = if plus.hovered() {
                theme::text()
            } else {
                theme::muted()
            };
            let c = rect.center();
            ui.painter().line_segment(
                [c - Vec2::new(7.0, 0.0), c + Vec2::new(7.0, 0.0)],
                egui::Stroke::new(1.6, col),
            );
            ui.painter().line_segment(
                [c - Vec2::new(0.0, 7.0), c + Vec2::new(0.0, 7.0)],
                egui::Stroke::new(1.6, col),
            );
            if plus.on_hover_text("New space").clicked() {
                self.new_space();
            }
            ui.add_space(6.0);
            let mut clicked = None;
            for s in &self.cfg.spaces {
                let live = s
                    .panes
                    .iter()
                    .any(|p| self.program_runs(&format!("{}/{}", s.id, p.id)));
                let selected = self.selected.as_deref() == Some(s.id.as_str());
                let color = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                if theme::pal().glass.enabled {
                    if selected {
                        ui.painter().rect_filled(
                            rect,
                            8.,
                            theme::pal().glass.tint(theme::selected(), 1.),
                        );
                    }
                    crate::glass::icon(ui, rect, &resp, 8.);
                } else if selected || resp.hovered() {
                    ui.painter().rect_filled(
                        rect.shrink(1.0),
                        8.0,
                        if selected {
                            theme::selected()
                        } else {
                            theme::hover()
                        },
                    );
                }
                let sq = egui::Rect::from_center_size(rect.center(), Vec2::splat(18.0));
                ui.painter().rect_filled(
                    sq,
                    4.0,
                    if selected || resp.hovered() {
                        color
                    } else {
                        color.gamma_multiply(0.8)
                    },
                );
                if live {
                    ui.painter().circle_filled(
                        sq.right_bottom() + Vec2::new(1.0, 1.0),
                        3.5,
                        theme::running(),
                    );
                }
                if resp.clicked() {
                    clicked = Some(s.id.clone());
                }
                resp.on_hover_text(s.display_name());
            }
            if let Some(c) = clicked {
                self.selected = Some(c);
            }
        });
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        // its left + right margins
        self.sidebar_w = ui.max_rect().width() + (theme::m(18.0) + theme::m(12.0)) as f32;
        // footer: running count, version / update, settings
        egui::Panel::bottom("sidebar-footer")
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 2,
                right: 0,
                top: 6,
                bottom: 0,
            }))
            .show(ui, |ui| self.sidebar_footer(ui));
        ui.add_space(6.0);
        let mut new_space = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Spaces").color(theme::muted()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if chrome::plus_button(ui, "New space").clicked() {
                    new_space = true;
                }
            });
        });
        ui.add_space(2.0);
        let q = self.search.to_lowercase();
        let mut clicked = None;
        let mut edit_space: Option<String> = None;
        // drag a row by its grip (or anywhere on it) to reorder; only when not searching
        let can_drag = q.is_empty();
        let row_h = theme::sidebar_row();
        let dragging = self.drag_space.clone().filter(|_| can_drag);
        let (ptr, down) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
        let mut drag_start: Option<String> = None;
        let mut drop: Option<(String, usize)> = None;
        // the space the dragged one lands before (None: at the end)
        let mut drop_before: Option<String> = None;
        let mut float: Option<(egui::Rect, String)> = None;
        let mut new_task_for: Option<String> = None;
        let mut toggle_tasks: Option<String> = None;
        let mut task_act: Option<(String, TaskAct)> = None;
        self.tasks.refresh(&self.cfg);
        self.repos
            .refresh(self.selected.as_deref().and_then(|s| self.cfg.space(s)));
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let pitch = row_h + ui.spacing().item_spacing.y;
                let top = ui.cursor().top();
                // each space, then its tasks under it (while dragging a space, no tasks)
                let mut ordered: Vec<&Space> = Vec::new();
                for s in self.cfg.spaces.iter().filter(|s| {
                    s.parent().is_none_or(|p| self.cfg.space(p).is_none())
                }) {
                    ordered.push(s);
                    if dragging.is_none() && !self.tasks_hidden.contains(&s.id) {
                        ordered.extend(
                            self.cfg
                                .spaces
                                .iter()
                                .filter(|t| t.parent() == Some(s.id.as_str())),
                        );
                    }
                }
                let visible: Vec<&Space> = ordered
                    .into_iter()
                    .filter(|s| {
                        q.is_empty() || {
                            let hay = format!("{} {} {}", s.id, s.display_name(), s.tags.join(" "))
                                .to_lowercase();
                            palette::fuzzy(&q, &hay)
                        }
                    })
                    .collect();
                let others: Vec<&Space> = visible
                    .iter()
                    .filter(|s| dragging.as_deref() != Some(s.id.as_str()))
                    .copied()
                    .collect();
                // where the dragged space would land, from the pointer
                let target = dragging.as_ref().map(|_| {
                    ptr.map(|p| ((p.y - self.drag_off - top) / pitch).round().max(0.0) as usize)
                        .unwrap_or(0)
                        .min(others.len())
                });
                let mut slots: Vec<Option<&Space>> = others.iter().map(|s| Some(*s)).collect();
                if let Some(t) = target {
                    slots.insert(t, None); // the empty spot
                }
                if dragging.is_none() {
                    slots = visible.iter().map(|s| Some(*s)).collect();
                }
                // a task's row holds two lines (name, branch and changes)
                let task_h = row_h.max((theme::fs(14.0) + theme::fs(11.5)) * 1.35 + 12.0);
                for slot in slots {
                    let h = match slot {
                        Some(s) if s.task.is_some() => task_h,
                        _ => row_h,
                    };
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
                    let Some(s) = slot else {
                        // dotted outline where the space will drop
                        let id = dragging.clone().unwrap_or_default();
                        ui.interact(rect, egui::Id::unique(("space-row", &id)), Sense::drag());
                        chrome::dotted_rect(ui.painter(), rect.shrink(1.0), theme::radius(), theme::accent());
                        float = Some((rect, id));
                        continue;
                    };
                    let rid = egui::Id::unique(("space-row", &s.id));
                    let is_task = s.task.is_some();
                    let resp = ui.interact(
                        rect,
                        rid,
                        if can_drag && !is_task {
                            Sense::click_and_drag()
                        } else {
                            Sense::click()
                        },
                    );
                    let row_name = s.display_name().to_string();
                    let row_on = self.selected.as_deref() == Some(s.id.as_str());
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::ListItem, true, row_on, &row_name)
                    });
                    // right-click: a space makes tasks, a task has its own menu
                    let sid_menu = s.id.clone();
                    let n_tasks = self
                        .cfg
                        .spaces
                        .iter()
                        .filter(|t| t.parent() == Some(s.id.as_str()))
                        .count();
                    let hidden = self.tasks_hidden.contains(&s.id);
                    resp.context_menu(|ui| {
                        // items as wide as the menu, their highlights lined up
                        ui.set_min_width(210.0);
                        ui.with_layout(
                            egui::Layout::top_down_justified(egui::Align::LEFT),
                            |ui| {
                        if is_task {
                            if let Some(a) = task_menu(ui) {
                                task_act = Some((sid_menu.clone(), a));
                            }
                        } else {
                            if ui.button("New task…").clicked() {
                                new_task_for = Some(sid_menu.clone());
                            }
                            if n_tasks > 0 {
                                let label = if hidden {
                                    format!("Show its tasks ({n_tasks})")
                                } else {
                                    format!("Hide its tasks ({n_tasks})")
                                };
                                if ui.button(label).clicked() {
                                    toggle_tasks = Some(sid_menu.clone());
                                }
                            }
                        }
                            },
                        );
                    });
                    // start only after a real move (a click must stay a click)
                    if resp.dragged() && self.drag_space.is_none() && drag_start.is_none() {
                        if let Some((o, now)) =
                            ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()))
                        {
                            if (now - o).length() > 6.0 {
                                drag_start = Some(s.id.clone());
                                self.drag_off = o.y - rect.top();
                            }
                        }
                    }
                    // rows slide to their new place (measured from the list's top, so
                    // scrolling moves them all at once, without a ripple)
                    let origin = ui.min_rect().top();
                    let y = origin
                        + ui.ctx().animate_value_with_time(
                            rid.with("y"),
                            rect.top() - origin,
                            0.14,
                        );
                    let draw = rect.translate(Vec2::new(0.0, y - rect.top()));
                    let live = s
                        .panes
                        .iter()
                        .filter(|p| self.program_runs(&format!("{}/{}", s.id, p.id)))
                        .count();
                    let selected = self.selected.as_deref() == Some(s.id.as_str());
                    // pointer anywhere over the row (its gear on top included), so the gear doesn't flicker
                    let hot = ui.rect_contains_pointer(rect) && dragging.is_none();
                    if is_task {
                        tasks_ui::paint_task_row(
                            ui,
                            ui.painter(),
                            draw,
                            s,
                            selected,
                            hot,
                            self.task_state(s),
                            self.tasks.changes(&s.id),
                            !self.cfg.spaces.iter().any(|o| {
                                o.parent() == s.parent()
                                    && self.cfg.spaces.iter().position(|x| x.id == o.id)
                                        > self.cfg.spaces.iter().position(|x| x.id == s.id)
                            }),
                        );
                        if resp.clicked() {
                            clicked = Some(s.id.clone());
                        }
                        if hot {
                            resp.on_hover_text(format!(
                                "{}\n{}",
                                s.task.as_ref().map(|t| t.branch.as_str()).unwrap_or(""),
                                s.folder.clone().unwrap_or_default()
                            ));
                        }
                        continue;
                    }
                    let folded = if self.tasks_hidden.contains(&s.id) { n_tasks } else { 0 };
                    let gear =
                        paint_space_row(ui, ui.painter(), draw, s, selected, hot, live, folded);
                    // a console in this space wants a look: a dot on the space's square
                    if self
                        .attention
                        .keys()
                        .any(|t| t.split_once('/').is_some_and(|(sp, _)| sp == s.id))
                    {
                        let c = draw.left_center() + Vec2::new(21.0, -5.0);
                        ui.painter().circle_filled(c, 4.5, theme::chrome());
                        ui.painter().circle_filled(c, 3.5, theme::attention());
                    } else if self
                        .link_down
                        .iter()
                        .any(|t| t.split_once('/').is_some_and(|(sp, _)| sp == s.id))
                    {
                        // a connection of this space is down: a ring until it is back
                        let c = draw.left_center() + Vec2::new(21.0, -5.0);
                        ui.painter().circle_filled(c, 4.5, theme::chrome());
                        ui.painter()
                            .circle_stroke(c, 3.0, egui::Stroke::new(1.5, theme::waiting()));
                    }
                    if hot && selected && dragging.is_none() {
                        let g = ui.interact(gear, rid.with("gear"), Sense::click());
                        chrome::paint_gear(ui.painter(), gear, g.hovered());
                        if g.on_hover_text("Edit space").clicked() {
                            edit_space = Some(s.id.clone());
                        }
                    }
                    if resp.clicked() {
                        clicked = Some(s.id.clone());
                    }
                    // double-click: show or hide its tasks
                    if resp.double_clicked() && n_tasks > 0 {
                        toggle_tasks = Some(s.id.clone());
                    }
                    if hot {
                        let tip = if n_tasks > 0 {
                            format!(
                                "\nDouble-click to {} its {n_tasks} task(s)",
                                if self.tasks_hidden.contains(&s.id) { "show" } else { "hide" }
                            )
                        } else {
                            String::new()
                        };
                        let git = match self.tasks.working(&s.id) {
                            Some((b, c)) if c.files > 0 => format!(
                                "\n{b} · {} changed (+{} −{})",
                                c.files, c.added, c.removed
                            ),
                            Some((b, _)) => format!("\n{b} · nothing to commit"),
                            None => String::new(),
                        };
                        // only when there is something the row does not say already
                        let body = format!("{}{git}{tip}", s.folder.clone().unwrap_or_default());
                        let body = body.trim();
                        if !body.is_empty() {
                            resp.on_hover_text(format!("{}\n{body}", s.display_name()));
                        }
                    }
                }
                if let (Some(id), Some(t)) = (dragging.clone(), target) {
                    if !down {
                        drop_before = others.get(t).map(|s| s.id.clone());
                        drop = Some((id, t));
                    }
                }
                if self.cfg.spaces.is_empty() {
                    ui.label(
                        RichText::new(
                            "No spaces yet. Create one with + above\n(or the CLI: agentdeck space add <id>)",
                        )
                        .color(theme::muted()),
                    );
                }
            });
        // the dragged space floats under the pointer, above everything
        if let (Some((slot, id)), Some(p)) = (float, ptr) {
            if let Some(s) = self.cfg.space(&id).cloned() {
                let r = egui::Rect::from_min_size(
                    egui::pos2(slot.left(), p.y - self.drag_off),
                    slot.size(),
                );
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::unique("space-drag"),
                ));
                painter.add(
                    egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(120),
                    }
                    .as_shape(r, theme::radius()),
                );
                painter.rect_filled(r, theme::radius(), theme::card());
                painter.rect_stroke(
                    r,
                    theme::radius(),
                    egui::Stroke::new(1.0, theme::accent()),
                    egui::StrokeKind::Inside,
                );
                let live = s
                    .panes
                    .iter()
                    .filter(|pn| self.program_runs(&format!("{}/{}", s.id, pn.id)))
                    .count();
                paint_space_row(ui, &painter, r, &s, false, false, live, 0);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if let Some(c) = clicked {
            self.selected = Some(c);
        }
        if new_space {
            self.new_space();
        }
        if let Some(id) = new_task_for {
            self.open_new_task(&id);
        }
        if let Some(id) = toggle_tasks {
            if !self.tasks_hidden.remove(&id) {
                self.tasks_hidden.insert(id);
            }
            self.save_ui_state();
        }
        if let Some((id, a)) = task_act {
            self.task_action(&id, a);
        }
        if let Some(id) = edit_space {
            // the gear also switches to that space, so the editor matches what you see
            self.selected = Some(id.clone());
            if let Some(s) = self.cfg.space(&id) {
                self.editor = Some(editor::Editor::Space(Box::new(editor::SpaceDraft::edit(s))));
            }
        }
        if let Some(id) = drag_start {
            self.drag_space = Some(id);
        }
        if let Some((id, _)) = drop {
            self.drag_space = None;
            self.move_space_before(&id, drop_before.as_deref());
        } else if self.drag_space.is_some() && !down {
            self.drag_space = None;
        }
    }

    /// Bottom of the sidebar: what runs, version / update, and the settings menu.
    fn sidebar_footer(&mut self, ui: &mut egui::Ui) {
        let running = self.running_count();
        if let Some((m, err, at)) = self.message.clone() {
            if at.elapsed() < Duration::from_secs(8) {
                ui.add(
                    egui::Label::new(RichText::new(m).small().color(if err {
                        theme::failed()
                    } else {
                        theme::muted()
                    }))
                    .wrap(),
                );
                ui.add_space(4.0);
            }
        }
        let mut menu: Option<MenuItem> = None;
        let row =
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("● {running} running")).small().color(
                    if running > 0 {
                        theme::running()
                    } else {
                        theme::muted()
                    },
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    menu = self.gear_menu(ui);
                    self.update_status(ui);
                });
            });
        self.update_popover(
            ui.ctx(),
            row.response.rect.left_top() + Vec2::new(0.0, -6.0),
        );
        self.handle_menu(ui.ctx(), menu);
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

    /// The gear button and its menu; a dot on it while an update waits.
    fn gear_menu(&mut self, ui: &mut egui::Ui) -> Option<MenuItem> {
        let mut menu = None;
        let gear = chrome::gear_button(ui).on_hover_text("Settings and more");
        if self.update_pending() {
            ui.painter().circle_filled(
                gear.rect.right_top() + Vec2::new(-5.0, 5.0),
                3.5,
                theme::accent(),
            );
        }
        egui::Popup::menu(&gear).show(|ui| {
            for (key, label) in [
                (MenuItem::Discover, "Discover sessions"),
                (MenuItem::Theme, "Theme"),
                (MenuItem::Profiles, "Profiles"),
                (MenuItem::Settings, "Settings"),
                (MenuItem::Folder, "Open config folder"),
                (MenuItem::Update, "Check for updates"),
            ]
            .into_iter()
            // the Store version is updated by the Store
            .filter(|(k, _)| !(*k == MenuItem::Update && agentdeck_core::packaged::is_packaged()))
            .chain([
                (MenuItem::Doctor, "Diagnostics"),
                (MenuItem::Logs, "Open logs"),
            ]) {
                if ui.button(label).clicked() {
                    menu = Some(key);
                    // also when picked by keyboard or a screen reader (no click to close it)
                    ui.close();
                }
            }
        });
        menu
    }

    fn handle_menu(&mut self, ctx: &egui::Context, menu: Option<MenuItem>) {
        match menu {
            Some(MenuItem::Discover) => self.open_discover(),
            Some(MenuItem::Theme) => self.open_theme_editor(),
            Some(MenuItem::Profiles) => {
                self.editor = Some(editor::Editor::Profiles(editor::ProfilesDraft::new(
                    &self.cfg,
                )))
            }
            Some(MenuItem::Settings) => {
                let st = self.cfg.settings.clone();
                self.settings.open(&st);
                self.settings
                    .set_accounts(agentdeck_core::accounts::list(&self.cfg));
            }
            Some(MenuItem::Folder) => self.open_folder(),
            Some(MenuItem::Update) => {
                self.update_dismissed = None;
                self.updater.check(ctx, false);
            }
            Some(MenuItem::Doctor) => self.run_doctor(),
            Some(MenuItem::Logs) => self.open_logs(),
            None => {}
        }
    }

    pub fn run_doctor(&mut self) {
        if let Some(h) = &self.home {
            let exe_dir = std::env::current_exe()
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
            let _ = std::process::Command::new("explorer").arg(dir).spawn();
        }
    }

    /// Files over the window but not over a console: say what a drop does; when dropped,
    /// offer what they would add (spaces, profiles, themes) in a dialog.
    fn drop_ui(&mut self, ctx: &egui::Context, hovering: bool, pos: Option<egui::Pos2>) {
        let taken = ctx.data(|d| d.get_temp::<bool>(chrome::drop_taken_id()).unwrap_or(false));
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() && !taken {
            let o = drop_import::offer(&self.cfg, &dropped);
            if o.is_empty() {
                self.note(o.notes.join("; "), true);
            } else {
                self.drop_offer = Some(o);
            }
        }
        // over a console the console lights up; elsewhere a hint covers the window
        let over_console = pos.is_some_and(|p| {
            ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("agentdeck-console-area")))
                .is_some_and(|r| r.contains(p))
        });
        if hovering {
            // no mouse moves arrive during a drag: look again soon to follow the pointer
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        if hovering && !over_console {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("drop-hint"),
            ));
            let a = theme::accent();
            painter.rect(
                screen.shrink(6.0),
                theme::panel_radius(),
                Color32::from_black_alpha(140),
                egui::Stroke::new(2.0, a),
                egui::StrokeKind::Inside,
            );
            let lines = [
                ("Drop to add", 20.0, theme::text()),
                ("a folder → a new space for it", 14.0, theme::muted()),
                ("an AgentDeck config → its spaces", 14.0, theme::muted()),
                (
                    ".bat / .cmd / .ps1 launcher → imported as a space",
                    14.0,
                    theme::muted(),
                ),
                ("a theme file → installed", 14.0, theme::muted()),
                (
                    "(drop on a console instead to type the path)",
                    12.0,
                    theme::muted(),
                ),
            ];
            let mut y = screen.center().y - 80.0;
            for (t, size, col) in lines {
                let g = painter.layout_no_wrap(t.into(), egui::FontId::proportional(size), col);
                painter.galley(egui::pos2(screen.center().x - g.size().x / 2.0, y), g, col);
                y += size + 12.0;
            }
        }
        let Some(o) = &self.drop_offer else { return };
        let mut add = false;
        let mut close = false;
        egui::Modal::new(egui::Id::unique("agentdeck-drop"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Add to AgentDeck")
                            .size(crate::theme::fs(18.0))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        for s in &o.spaces {
                            let col = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::new(12.0, 18.0), Sense::hover());
                                ui.painter().rect_filled(
                                    egui::Rect::from_center_size(r.center(), Vec2::splat(10.0)),
                                    3.0,
                                    col,
                                );
                                ui.label(
                                    RichText::new(format!("Space “{}”", s.display_name())).strong(),
                                );
                                let taken = self.cfg.space(&s.id).is_some();
                                let mut what = vec![match s.panes.len() {
                                    0 => "no panes yet".to_string(),
                                    1 => "1 pane".to_string(),
                                    n => format!("{n} panes"),
                                }];
                                if taken {
                                    what.push(format!("“{}” exists: added as a copy", s.id));
                                }
                                ui.label(
                                    RichText::new(what.join(" · "))
                                        .small()
                                        .color(theme::muted()),
                                );
                            });
                            if let Some(f) = &s.folder {
                                ui.label(RichText::new(f).small().color(theme::muted()));
                            }
                            ui.add_space(4.0);
                        }
                        for (k, _) in &o.profiles {
                            ui.label(format!("Profile “{k}”"));
                        }
                        for (name, _) in &o.themes {
                            ui.label(format!("Theme “{name}” (installed and switched to)"));
                        }
                        for n in &o.notes {
                            ui.label(
                                RichText::new(format!("• {n}"))
                                    .small()
                                    .color(theme::waiting()),
                            );
                        }
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Add").strong())
                            .fill(theme::darken(theme::accent())),
                        Some(crate::theme::accent()),
                    )
                    .clicked()
                    {
                        add = true;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        close = true;
                    }
                });
            });
        if add {
            let Some(o) = self.drop_offer.take() else {
                return;
            };
            let mut added = Vec::new();
            if !o.spaces.is_empty() || !o.profiles.is_empty() {
                let mut ids = Vec::new();
                self.edit(|c| ids = drop_import::apply(c, &o));
                added.extend(ids.iter().map(|i| format!("space {i}")));
                if let Some(first) = ids.first() {
                    self.select(first);
                }
            }
            if let Some(h) = self.home.clone() {
                for (name, path) in &o.themes {
                    let dest = agentdeck_core::theme::file_path(h.shared_dir(), name);
                    let _ = std::fs::create_dir_all(agentdeck_core::theme::dir(h.shared_dir()));
                    match std::fs::copy(path, &dest) {
                        Ok(_) => {
                            let n = name.clone();
                            self.edit(|c| c.settings.theme = n);
                            added.push(format!("theme {name}"));
                        }
                        Err(e) => self.note(format!("theme {name}: {e}"), true),
                    }
                }
            }
            if !added.is_empty() {
                self.note(format!("added {}", added.join(", ")), false);
            }
        } else if close {
            self.drop_offer = None;
        }
    }

    /// The space switcher in its own small window, in the middle of the screen the mouse
    /// is on, above everything.
    fn switcher_window(&mut self, ctx: &egui::Context) {
        // tall enough for the longer list: the spaces, or the biggest space's tabs
        let n = self
            .cfg
            .spaces
            .iter()
            .map(|s| s.panes.len() + 1)
            .chain(std::iter::once(self.cfg.spaces.len()))
            .max()
            .unwrap_or(1);
        let size = egui::vec2(480.0, switcher::height(n));
        let ppp = ctx.pixels_per_point().max(0.1);
        let pos = chrome::work_area_at_mouse().map(|[l, t, r, b]| {
            let (cx, cy) = ((l + r) as f32 / 2.0, (t + b) as f32 / 2.0);
            egui::pos2(cx / ppp - size.x / 2.0, cy / ppp - size.y / 2.0)
        });
        let mut builder = egui::ViewportBuilder::default()
            .with_title("AgentDeck")
            .with_inner_size(size)
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(true);
        if let Some(p) = pos {
            builder = builder.with_position(p);
        }
        let running = self.running.clone();
        let cfg = self.cfg.clone();
        let recent = self.recent_spaces.clone();
        // each space's tabs: Overview, then its panes (open / running / not started)
        let tab_rows: std::collections::HashMap<String, Vec<switcher::TabRow>> = cfg
            .spaces
            .iter()
            .map(|s| {
                let scol = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
                let mut v = vec![switcher::TabRow {
                    target: None,
                    name: "Overview".into(),
                    color: scol,
                    open: true,
                    running: false,
                }];
                for p in &s.panes {
                    let t = format!("{}/{}", s.id, p.id);
                    v.push(switcher::TabRow {
                        open: self.sessions.contains_key(&t),
                        running: running.contains_key(&t),
                        target: Some(t),
                        name: p.display_name().to_string(),
                        color: theme::hex(p.color.as_deref()).unwrap_or(scol),
                    });
                }
                (s.id.clone(), v)
            })
            .collect();
        let sw = &mut self.switcher;
        let first = sw.frames_shown() == 0;
        let picked = ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("agentdeck-switcher"),
            builder,
            |ctx, _class| {
                if first {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                let mut out = None;
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(theme::panel())
                            .stroke(egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.5)))
                            .inner_margin(16),
                    )
                    .show(ctx, |ui| {
                        out = sw.ui(
                            ui,
                            &cfg,
                            &recent,
                            |id| {
                                running
                                    .keys()
                                    .filter(|t| t.split_once('/').is_some_and(|(s, _)| s == id))
                                    .count()
                            },
                            |id| tab_rows.get(id).cloned().unwrap_or_default(),
                        );
                    });
                out
            },
        );
        match picked {
            Some(switcher::Picked::Space(id)) => {
                self.select(&id);
                if let Some(Some(t)) = self.tabs.get(&id) {
                    if let Some(s) = self.sessions.get_mut(t) {
                        s.want_focus = true;
                    }
                }
                notify::show_main();
                self.switcher_before = None;
            }
            Some(switcher::Picked::Tab {
                space,
                target,
                start,
            }) => {
                self.select(&space);
                match target {
                    None => {
                        self.tabs.insert(space, None);
                    }
                    Some(t) if start => self.start(&t, false),
                    Some(t) => {
                        self.tabs.insert(space, Some(t.clone()));
                        if let Some(s) = self.sessions.get_mut(&t) {
                            s.want_focus = true;
                        }
                    }
                }
                notify::show_main();
                self.switcher_before = None;
            }
            // Esc / clicked elsewhere: AgentDeck's window stays as it was
            Some(switcher::Picked::Dismissed) => self.switcher_before = None,
            None => {}
        }
    }

    /// Restart for an update while consoles run: keep them running or close them.
    fn restart_dialog_ui(&mut self, ctx: &egui::Context) {
        let n = self
            .sessions
            .values()
            .filter(|s| s.is_hosted() && !s.exited())
            .count();
        let mut choice: Option<bool> = None;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("agentdeck-restart"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    RichText::new("Restart to update")
                        .size(crate::theme::fs(18.0))
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(format!(
                    "{n} console(s) are running. Keep them running through the restart? \
                     They come back in their tabs when AgentDeck opens again."
                ));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(
                        ui,
                        egui::Button::new(RichText::new("Keep them running").strong())
                            .fill(theme::darken(theme::accent())),
                        Some(crate::theme::accent()),
                    )
                    .clicked()
                    {
                        choice = Some(true);
                    }
                    if crate::glass::action(ui, egui::Button::new("Close them"), None).clicked() {
                        choice = Some(false);
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        cancel = true;
                    }
                });
            });
        if let Some(keep) = choice {
            self.restart_dialog = false;
            self.keep_consoles = keep;
            self.allow_close = true;
            updater::restart(ctx);
        } else if cancel {
            self.restart_dialog = false;
        }
    }

    fn doctor_ui(&mut self, ctx: &egui::Context) {
        use agentdeck_core::doctor::Level;
        let Some(checks) = self.doctor.clone() else {
            return;
        };
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-doctor"))
            .frame(theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(640.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Diagnostics")
                            .size(crate::theme::fs(18.0))
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if chrome::close_x(ui).clicked() {
                            close = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(
                        "What AgentDeck needs on this PC. Send this to whoever helps you.",
                    )
                    .small()
                    .color(theme::muted()),
                );
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .show(ui, |ui| {
                        for c in &checks {
                            let (mark, col) = match c.level {
                                Level::Ok => ("✓", theme::running()),
                                Level::Warn => ("!", theme::waiting()),
                                Level::Fail => ("✗", theme::failed()),
                            };
                            ui.horizontal_top(|ui| {
                                ui.label(RichText::new(mark).strong().color(col));
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&c.what).strong());
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&c.detail)
                                                .small()
                                                .color(theme::text_dim()),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(ui, egui::Button::new("Copy"), None).clicked() {
                        ui.ctx().copy_text(agentdeck_core::doctor::render(&checks));
                    }
                    if crate::glass::action(ui, egui::Button::new("Open logs"), None).clicked() {
                        self.open_logs();
                    }
                    if crate::glass::action(ui, egui::Button::new("Run again"), None).clicked() {
                        self.run_doctor();
                    }
                    if crate::glass::action(ui, egui::Button::new("Close"), None).clicked() {
                        close = true;
                    }
                });
            });
        if close || resp.should_close() {
            self.doctor = None;
        }
    }

    /// The top bar (our title bar): search + sidebar toggle | tabs of the space + "+" | drag | window buttons.
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let left_w = if self.sidebar_slim {
            52.0
        } else {
            self.sidebar_w
        };
        let mut open_palette = false;
        let mut toggle = false;
        let mut act: Option<TabAct> = None;
        let mut add_pane = false;
        let mut jump: Option<String> = None; // picked in the inbox
                                             // the whole bar moves the window and double-click maximizes/restores; added first,
                                             // so the tabs and buttons drawn on top of it keep their own clicks
                                             // from the window's very top edge (the bar's margin included) down to the bar's end
        let inner = ui.max_rect();
        chrome::set_tab_floor(inner.bottom());
        let screen = ui.ctx().content_rect();
        let bar = egui::Rect::from_min_max(
            egui::pos2(screen.left(), screen.top()),
            egui::pos2(screen.right(), inner.bottom()),
        );
        // its own child ui: the bar's ui clips to inside its margin
        let mut under = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        under.set_clip_rect(bar);
        chrome::drag_area(&mut under, bar);
        ui.horizontal(|ui| {
            // left block, aligned with the sidebar
            ui.allocate_ui_with_layout(
                Vec2::new(left_w - theme::m(18.0) as f32, 30.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    // the whole width, so the tabs start at the same place after the sidebar
                    // whatever is in this block
                    ui.set_min_width(left_w - theme::m(18.0) as f32);
                    if self.sidebar_slim {
                        // centered over the slim rail's icons, not after the bar's margin
                        let r = egui::Rect::from_center_size(
                            egui::pos2(screen.left() + 26.0, ui.max_rect().center().y),
                            Vec2::new(28.0, 24.0),
                        );
                        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
                        c.set_clip_rect(r);
                        toggle = sidebar_toggle(&mut c, true).clicked();
                    } else {
                        let w = (left_w - theme::m(18.0) as f32 - 46.0).max(60.0);
                        open_palette = chrome::search_button(ui, w).clicked();
                        toggle = sidebar_toggle(ui, false).clicked();
                    }
                },
            );
            ui.add_space(4.0);
            // tabs of the selected space
            if let Some(sid) = self.selected.clone() {
                let space = self.cfg.space(&sid).cloned();
                let current = self
                    .tabs
                    .get(&sid)
                    .cloned()
                    .flatten()
                    .filter(|t| self.sessions.contains_key(t) || self.web.has(t));
                // consoles shown together with the current one (split view)
                let shown_split: Vec<String> = match (&current, self.splits.get(&sid)) {
                    (Some(c), Some(l)) if split::contains(l, c) => l.concat(),
                    _ => Vec::new(),
                };
                // tabs scroll sideways instead of running into the window buttons
                // room for: +, inbox, keyboard, manual and the window buttons
                let tabs_w = (ui.available_width() - 294.0).max(80.0);
                let mut tab_list: Vec<(String, String, bool)> = Vec::new();
                let mut tab_drag: Option<Option<String>> = None;
                let mut tab_drop = false;
                // while a tab is dragged: the bar's top, the other tabs in order, where it lands
                let mut strip_y: Option<f32> = None;
                let mut tab_order: Vec<String> = Vec::new();
                let mut tab_target: Option<usize> = None;
                let mut float_tab: Option<String> = None;
                let mut tab_menu: Option<(String, TabMenu)> = None;
                // "Move to space": the other spaces, and the pick (console, space)
                let move_to: Vec<(String, String)> = self
                    .cfg
                    .spaces
                    .iter()
                    .filter(|s| s.id != sid && s.task.is_none())
                    .map(|s| (s.id.clone(), s.display_name().to_string()))
                    .collect();
                let mut move_pick: Option<(String, String)> = None;
                // where each tab is, to count the ones scrolled out of sight
                let mut tab_rects: Vec<egui::Rect> = Vec::new();
                // the mouse wheel over the tabs scrolls them sideways
                if let Some(strip) = self.tab_strip {
                    if ui.rect_contains_pointer(strip) {
                        ui.ctx().input_mut(|i| {
                            let d = i.smooth_scroll_delta.y;
                            if d != 0.0 && i.smooth_scroll_delta.x == 0.0 {
                                i.smooth_scroll_delta.x = d;
                                i.smooth_scroll_delta.y = 0.0;
                            }
                        });
                    }
                }
                let mut strip_area = egui::ScrollArea::horizontal()
                    .id_salt("tabs")
                    .max_width(tabs_w)
                    .auto_shrink([true, true])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
                if let Some(x) = self.tab_scroll_to.take() {
                    strip_area = strip_area.horizontal_scroll_offset(x);
                }
                let tabs_out = strip_area.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // tabs start past the panel's rounded corner, a gap between them
                        ui.add_space(chrome::tab_inset());
                        ui.spacing_mut().item_spacing.x = chrome::tab_spacing();
                        let (over, _, over_resp) = chrome::tab(
                            ui,
                            egui::Id::unique(("tab", &sid)),
                            "Overview",
                            None,
                            None,
                            None,
                            current.is_none(),
                            false,
                        );
                        tab_rects.push(over_resp.rect);
                        if over {
                            act = Some(TabAct::Overview(sid.clone()));
                        }
                        // tabs follow the order of the panes (drag a tab to move it)
                        let order = |t: &str| {
                            space
                                .as_ref()
                                .and_then(|s| {
                                    s.panes.iter().position(|p| t == format!("{sid}/{}", p.id))
                                })
                                .unwrap_or(usize::MAX)
                        };
                        let mut list: Vec<(&String, &terminal::Session)> = self
                            .sessions
                            .iter()
                            .filter(|(t, _)| t.starts_with(&format!("{sid}/")))
                            .collect();
                        list.sort_by_key(|(t, _)| order(t));
                        // dragging one of these tabs: it floats under the pointer and an
                        // empty slot opens where it will land (like the spaces in the sidebar)
                        let dragging = self
                            .drag_tab
                            .clone()
                            .filter(|d| list.iter().any(|(t, _)| *t == d));
                        let strip_top = ui.cursor().top();
                        strip_y = Some(strip_top);
                        let ptr = ui.ctx().pointer_latest_pos();
                        let over_strip = ptr.is_none_or(|p| p.y <= strip_top + chrome::TAB_H + 8.0);
                        let look = |t: &str| {
                            let pid = &t[sid.len() + 1..];
                            let pane = space.as_ref().and_then(|s| s.pane(pid));
                            let name = pane
                                .map(|p| p.display_name().to_string())
                                .unwrap_or_else(|| pane_fallback(pid));
                            let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                                .or_else(|| {
                                    theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                                })
                                .unwrap_or(theme::accent());
                            (name, pipe)
                        };
                        let mut gap_at: Option<usize> = None;
                        let mut gap_w = 0.0;
                        if let Some(d) = &dragging {
                            gap_w = chrome::tab_width(ui, &look(d).0, true, true, true);
                            let others: Vec<&String> =
                                list.iter().map(|(t, _)| *t).filter(|t| *t != d).collect();
                            let own = list.iter().position(|(t, _)| *t == d).unwrap_or(0);
                            gap_at = Some(match ptr.filter(|_| over_strip) {
                                // the slot whose middle the dragged tab's middle hasn't passed
                                Some(p) => {
                                    let mid = p.x - self.drag_off + gap_w / 2.0;
                                    let mut x = ui.cursor().left();
                                    let mut at = others.len();
                                    for (i, o) in others.iter().enumerate() {
                                        let w = chrome::tab_width(ui, &look(o).0, true, true, true);
                                        if mid < x + w / 2.0 {
                                            at = i;
                                            break;
                                        }
                                        x += w + chrome::tab_spacing();
                                    }
                                    at
                                }
                                // over the consoles: it keeps its own place
                                None => own,
                            });
                            tab_order = others.iter().map(|t| (*t).clone()).collect();
                            tab_target = gap_at;
                            float_tab = Some(d.clone());
                        }
                        let mut shown = 0;
                        for (t, sess) in list {
                            if dragging.as_deref() == Some(t.as_str()) {
                                continue;
                            }
                            if gap_at == Some(shown) {
                                chrome::tab_gap(
                                    ui,
                                    egui::Id::unique(("tab", dragging.as_deref())),
                                    gap_w,
                                );
                            }
                            shown += 1;
                            let pid = &t[sid.len() + 1..];
                            let pane = space.as_ref().and_then(|s| s.pane(pid));
                            let name = pane
                                .map(|p| p.display_name().to_string())
                                .unwrap_or_else(|| pane_fallback(pid));
                            let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                                .or_else(|| {
                                    theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                                })
                                .unwrap_or(theme::accent());
                            let dot = if sess.exited() {
                                theme::stopped()
                            } else if self.state_of(t) == Some(State::Running)
                                && !self.link_down.contains(t)
                            {
                                theme::running()
                            } else {
                                theme::waiting()
                            };
                            tab_list.push((
                                t.clone(),
                                name.clone(),
                                current.as_deref() == Some(t.as_str()),
                            ));
                            let attention = self.attention.get(t.as_str());
                            // an agent at work spins, one that finished shows a check
                            let dot = match (self.work.get(t.as_str()), attention.is_some()) {
                                (Some(Work::Done(_)), true) => {
                                    chrome::Mark::Done(theme::attention())
                                }
                                (_, true) => chrome::Mark::Dot(theme::attention()),
                                (Some(Work::Busy), _) => chrome::Mark::Spin(theme::waiting()),
                                (Some(Work::Done(_)), _) => chrome::Mark::Done(theme::running()),
                                (None, _) => chrome::Mark::Dot(dot),
                            };
                            // asked to stop, waiting for its program to end
                            let closing = self.close_when_done.contains(t);
                            let (dot, label) = if closing {
                                (
                                    chrome::Mark::Spin(theme::muted()),
                                    format!("{name} · closing…"),
                                )
                            } else {
                                (dot, name.clone())
                            };
                            let (clicked, close, resp) = chrome::tab(
                                ui,
                                egui::Id::unique(("tab", Some(t.as_str()))),
                                &label,
                                Some(dot),
                                Some(pipe),
                                Some(pane.map(chrome::Glyph::of).unwrap_or(chrome::Glyph::Shell)),
                                current.as_deref() == Some(t.as_str()) || shown_split.contains(t),
                                true,
                            );
                            tab_rects.push(resp.rect);
                            if resp.drag_started() {
                                tab_drag = Some(Some(t.clone()));
                                // where the pointer grabbed it, from its left
                                if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                                    self.drag_off = o.x - resp.rect.left();
                                }
                            }
                            if resp.drag_stopped() {
                                tab_drop = true;
                            }
                            if resp.clicked() {
                                resp.scroll_to_me(None);
                            }
                            if close {
                                act = Some(TabAct::Close(t.clone()));
                            } else if clicked {
                                act = Some(TabAct::Show(t.clone()));
                            }
                            // right click: find, save the output, broadcast typing
                            let members = self.broadcast.get(&sid);
                            let in_bc = members.is_some_and(|m| m.contains(t));
                            let any_bc = members.is_some_and(|m| !m.is_empty());
                            let phone_on = self.cfg.settings.phone.enabled;
                            let phone_muted = self.cfg.settings.phone.mute.iter().any(|m| m == t);
                            resp.context_menu(|ui| {
                                // items as wide as the menu, their highlights lined up
                                ui.with_layout(
                                    egui::Layout::top_down_justified(egui::Align::LEFT),
                                    |ui| {
                                        let mut pick =
                                            |ui: &mut egui::Ui, label: &str, m: TabMenu| {
                                                if ui.button(label).clicked() {
                                                    tab_menu = Some((t.clone(), m));
                                                    ui.close();
                                                }
                                            };
                                        pick(ui, "Find…   Ctrl+Shift+F", TabMenu::Find);
                                        pick(ui, "Save output…", TabMenu::Save);
                                        ui.separator();
                                        pick(ui, "Rename…", TabMenu::Rename);
                                        pick(ui, "Restart", TabMenu::Restart);
                                        pick(ui, "Close other tabs", TabMenu::CloseOthers);
                                        ui.separator();
                                        pick(ui, "Open in its own window", TabMenu::PopOut);
                                        if phone_on {
                                            pick(
                                                ui,
                                                if phone_muted {
                                                    "Notify the phone again"
                                                } else {
                                                    "Mute on the phone"
                                                },
                                                TabMenu::PhoneMute,
                                            );
                                        }
                                        if !move_to.is_empty() {
                                            ui.menu_button("Move to space", |ui| {
                                                for (id, name) in &move_to {
                                                    if ui.button(name).clicked() {
                                                        move_pick = Some((t.clone(), id.clone()));
                                                        ui.close();
                                                    }
                                                }
                                            });
                                        }
                                        ui.separator();
                                        pick(
                                            ui,
                                            "Type into all consoles of this space",
                                            TabMenu::BroadcastAll,
                                        );
                                        pick(
                                            ui,
                                            if in_bc {
                                                "Stop typing into this console with the others"
                                            } else {
                                                "Type into this console with the others"
                                            },
                                            TabMenu::BroadcastToggle,
                                        );
                                        if any_bc {
                                            pick(
                                                ui,
                                                "Stop typing into several consoles",
                                                TabMenu::BroadcastStop,
                                            );
                                        }
                                    },
                                );
                            });
                            if self.drag_tab.is_none() {
                                let title = sess.title().unwrap_or_else(|| t.clone());
                                resp.on_hover_text(match attention {
                                    Some(a) => format!("{name} {a}\n{title}"),
                                    None => title,
                                });
                            }
                        }
                        // browser tabs, after the consoles
                        let pipe = theme::hex(space.as_ref().and_then(|s| s.color.as_deref()))
                            .unwrap_or(theme::accent());
                        for w in self.web.of_space(&sid) {
                            // a browser pane named in its config says that name; else the page
                            let pane = space.as_ref().and_then(|s| s.pane(&w.id[sid.len() + 1..]));
                            let label = pane
                                .and_then(|p| p.name.clone())
                                .unwrap_or_else(|| w.label());
                            let pipe =
                                theme::hex(pane.and_then(|p| p.color.as_deref())).unwrap_or(pipe);
                            tab_list.push((
                                w.id.clone(),
                                label.clone(),
                                current.as_deref() == Some(w.id.as_str()),
                            ));
                            let (clicked, close, resp) = chrome::tab(
                                ui,
                                egui::Id::unique(("tab", Some(w.id.as_str()))),
                                &label,
                                None,
                                Some(pipe),
                                Some(chrome::Glyph::Web),
                                current.as_deref() == Some(w.id.as_str()),
                                true,
                            );
                            tab_rects.push(resp.rect);
                            if resp.clicked() {
                                resp.scroll_to_me(None);
                            }
                            if close {
                                act = Some(TabAct::Close(w.id.clone()));
                            } else if clicked {
                                act = Some(TabAct::Show(w.id.clone()));
                            }
                            if self.drag_tab.is_none() {
                                resp.on_hover_text(format!("{}\n{}", w.title, w.url));
                            }
                        }
                        // the empty slot goes last
                        if gap_at == Some(shown) {
                            chrome::tab_gap(
                                ui,
                                egui::Id::unique(("tab", dragging.as_deref())),
                                gap_w,
                            );
                        }
                    });
                });
                if let Some(d) = tab_drag {
                    self.drag_tab = d;
                }
                let strip_bottom = strip_y.map_or(f32::MAX, |y| y + chrome::TAB_H + 8.0);
                let ptr = ui
                    .ctx()
                    .pointer_latest_pos()
                    .or(self.drag_ptr.filter(|_| self.drag_tab.is_some()));
                self.drag_ptr = ptr.filter(|_| self.drag_tab.is_some());
                let over_strip = ptr.is_none_or(|p| p.y <= strip_bottom);
                // the dragged tab under the pointer: along the bar, or free over the consoles
                if let (Some(dt), Some(p), Some(y)) = (&float_tab, ptr, strip_y) {
                    let pid = &dt[sid.len() + 1..];
                    let pane = space.as_ref().and_then(|s| s.pane(pid));
                    let name = pane
                        .map(|p| p.display_name().to_string())
                        .unwrap_or_else(|| pane_fallback(pid));
                    let pipe = theme::hex(pane.and_then(|p| p.color.as_deref()))
                        .or_else(|| theme::hex(space.as_ref().and_then(|s| s.color.as_deref())))
                        .unwrap_or(theme::accent());
                    let dot = self
                        .attention
                        .contains_key(dt.as_str())
                        .then(theme::attention);
                    let dot = dot.or_else(|| {
                        self.sessions.get(dt).map(|s| {
                            if s.exited() {
                                theme::stopped()
                            } else if self.state_of(dt) == Some(State::Running) {
                                theme::running()
                            } else {
                                theme::waiting()
                            }
                        })
                    });
                    let w = chrome::tab_width(ui, &name, true, true, true);
                    let top = if over_strip {
                        y
                    } else {
                        p.y - chrome::TAB_H / 2.0
                    };
                    let r = egui::Rect::from_min_size(
                        egui::pos2(p.x - self.drag_off, top),
                        Vec2::new(w, chrome::TAB_H),
                    );
                    chrome::tab_float(
                        ui.ctx(),
                        r,
                        &name,
                        dot.map(chrome::Mark::Dot),
                        Some(pipe),
                        Some(pane.map(chrome::Glyph::of).unwrap_or(chrome::Glyph::Shell)),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if tab_drop || (self.drag_tab.is_some() && !ui.input(|i| i.pointer.any_down())) {
                    // let go outside the window: the console opens in a window of its own there
                    let outside = ptr.is_some_and(|p| !ui.ctx().content_rect().contains(p));
                    if outside && self.drag_tab.is_some() {
                        if let (Some(dt), Some(p)) = (self.drag_tab.take(), ptr) {
                            let origin = ui
                                .ctx()
                                .input(|i| i.viewport().inner_rect)
                                .map_or(egui::Pos2::ZERO, |r| r.min);
                            let at = origin + p.to_vec2() - Vec2::new(self.drag_off, 16.0);
                            self.popped_at.insert(dt.clone(), at);
                            self.popped.insert(dt);
                        }
                    } else if !over_strip {
                        // let go over the consoles: the space view splits with it
                        self.split_drop = self.drag_tab.take();
                    }
                    if let (Some(dt), Some(i)) = (self.drag_tab.take(), tab_target) {
                        let others: Vec<&String> = tab_order.iter().collect();
                        if let Some(space) = &space {
                            let pid = |t: &str| t[sid.len() + 1..].to_string();
                            let rest: Vec<&str> = space
                                .panes
                                .iter()
                                .map(|p| p.id.as_str())
                                .filter(|p| *p != pid(&dt))
                                .collect();
                            let to = match others.get(i) {
                                Some(o) => rest.iter().position(|p| *p == pid(o)),
                                None => others
                                    .last()
                                    .and_then(|o| rest.iter().position(|p| *p == pid(o)))
                                    .map(|n| n + 1),
                            };
                            if let Some(to) = to {
                                self.move_pane_to(&sid, &pid(&dt), to);
                            }
                        }
                    }
                }
                if let Some((t, to)) = move_pick {
                    self.move_console(&t, &to);
                }
                if let Some((t, m)) = tab_menu {
                    self.tab_menu(&sid, &t, m);
                    if m == TabMenu::Find {
                        act = Some(TabAct::Show(t));
                    }
                }
                // tabs out of sight fade out at the edge, with how many there are (a click
                // scrolls that way)
                let strip = tabs_out.inner_rect;
                self.tab_strip = Some(strip);
                // the tabs reach down into the panel: the fade covers them top to bottom
                // (top of the tabs to the bar's bottom edge, where they rest on the panel)
                let tabs_top = tab_rects
                    .iter()
                    .map(|r| r.top())
                    .fold(strip.top(), f32::min);
                let fade_strip =
                    egui::Rect::from_x_y_ranges(strip.x_range(), tabs_top..=inner.bottom());
                let row_mid = tab_rects.first().map_or(strip.center().y, |r| r.center().y);
                let off = tabs_out.state.clamped_offset().x;
                let max_off = (tabs_out.content_size.x - strip.width()).max(0.0);
                let left_n = tab_rects
                    .iter()
                    .filter(|r| r.center().x < strip.left())
                    .count();
                let right_n = tab_rects
                    .iter()
                    .filter(|r| r.center().x > strip.right())
                    .count();
                let step = strip.width() * 0.7;
                if off > 0.5 && chrome::tab_fade(ui, fade_strip, row_mid, true, left_n) {
                    self.tab_scroll_to = Some((off - step).max(0.0));
                }
                if off < max_off - 0.5 && chrome::tab_fade(ui, fade_strip, row_mid, false, right_n)
                {
                    self.tab_scroll_to = Some((off + step).min(max_off));
                }
                // "+": open a pane of this space, or make a new one in a click
                let plus = chrome::plus_button(ui, "New pane");
                let mut quick: Option<(agentdeck_core::model::QuickItem, String)> = None;
                let mut add_web = false;
                egui::Popup::menu(&plus).show(|ui| {
                    // the full form, first
                    if ui.button(RichText::new("New pane…").strong()).clicked() {
                        add_pane = true;
                        ui.close();
                    }
                    ui.separator();
                    ui.label(RichText::new("New").small().color(theme::muted()));
                    // a web page beside the consoles: after the terminals, before ssh
                    let mut web_shown = false;
                    let web_item = |ui: &mut egui::Ui, add_web: &mut bool| {
                        if menu_item(ui, chrome::Glyph::Web, "Browser tab").clicked() {
                            *add_web = true;
                            ui.close();
                        }
                    };
                    for item in agentdeck_core::model::quick_items(&self.cfg.settings) {
                        let glyph = chrome::Glyph::named(item.icon_name());
                        if item.kind == QuickKind::AskSsh && !web_shown {
                            web_item(ui, &mut add_web);
                            web_shown = true;
                        }
                        if item.kind == QuickKind::AskSsh {
                            // an icon, a box for user@host, and Connect
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                                chrome::paint_glyph(ui.painter(), r.center(), 18.0, glyph);
                                let box_ = ui.add(
                                    egui::TextEdit::singleline(&mut self.quick_ssh)
                                        .hint_text(item.label.as_str())
                                        .desired_width(120.0),
                                );
                                let ready = !self.quick_ssh.trim().is_empty();
                                let go = crate::glass::enabled_action(
                                    ui,
                                    ready,
                                    egui::Button::new("Connect"),
                                    None,
                                )
                                .clicked()
                                    || (box_.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        && ready);
                                if go {
                                    quick =
                                        Some((item.clone(), std::mem::take(&mut self.quick_ssh)));
                                    ui.close();
                                }
                            });
                        } else if menu_item(ui, glyph, &item.label).clicked() {
                            quick = Some((item.clone(), String::new()));
                            ui.close();
                        }
                    }
                    if !web_shown {
                        web_item(ui, &mut add_web);
                    }
                    // the panes of this space that are not running: in a submenu, so the menu
                    // stays short however many there are
                    if let Some(space) = &space {
                        let closed: Vec<&Pane> = space
                            .panes
                            .iter()
                            .filter(|p| {
                                let t = format!("{}/{}", space.id, p.id);
                                !self.sessions.get(&t).is_some_and(|s| !s.exited())
                                    && !self.web.has(&t)
                            })
                            .collect();
                        if !closed.is_empty() {
                            ui.separator();
                            ui.menu_button(format!("Open a pane ({})", closed.len()), |ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(320.0)
                                    .show(ui, |ui| {
                                        for p in &closed {
                                            let t = format!("{}/{}", space.id, p.id);
                                            if menu_item(ui, chrome::Glyph::of(p), p.display_name())
                                                .clicked()
                                            {
                                                act = Some(TabAct::Start(t));
                                                ui.close();
                                            }
                                        }
                                    });
                            });
                        }
                    }
                });
                if let (Some((item, host)), Some(space)) = (quick, &space) {
                    self.quick_pane(&space.id, &item, &host);
                }
                if add_web {
                    self.new_web_pane(&sid);
                }
            }
            // the rest: drag area + window buttons
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // close together, as one group
                ui.spacing_mut().item_spacing.x = 2.0;
                chrome::window_buttons(ui);
                // one help button: the manual and the keys
                let help = chrome::help_button(ui);
                let mut open_manual = false;
                egui::Popup::from_toggle_button_response(&help)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        if ui
                            .button(format!("Manual  ({})", crate::shortcuts::text("manual")))
                            .clicked()
                        {
                            open_manual = true;
                            ui.close();
                        }
                        ui.separator();
                        shortcuts_card(ui, &self.cfg.settings.hotkey);
                    });
                if open_manual {
                    self.help.open_at("");
                }
                let items = self.inbox_items();
                let waiting = items.iter().filter(|i| i.group == Inbox::NeedsYou).count();
                // development builds only: AGENTDECK_DEV_WAITING=3 shows the badge, to look at it
                #[cfg(debug_assertions)]
                let waiting = std::env::var("AGENTDECK_DEV_WAITING")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(waiting);
                let inbox = chrome::inbox_button(ui, waiting);
                if self.cfg.settings.inbox_as_board {
                    // the button opens the board instead of the list
                    if inbox.clicked() {
                        self.toggle_board();
                    }
                } else {
                    egui::Popup::from_toggle_button_response(&inbox)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            let recent: Vec<(String, String, String)> = self
                                .history
                                .iter()
                                .map(|(t, n, w, at)| {
                                    (
                                        t.clone(),
                                        n.clone(),
                                        format!("{w} · {} ago", short_age(at.elapsed())),
                                    )
                                })
                                .collect();
                            if let Some(t) = inbox_card(ui, &items, &recent) {
                                jump = Some(t);
                                ui.close();
                            }
                        });
                }
            });
        });
        if toggle {
            self.toggle_sidebar();
        }
        if let Some(t) = jump {
            self.show_console(&t);
        }
        if open_palette {
            self.palette.open();
        }
        if add_pane {
            if let Some(space) = self
                .selected
                .as_ref()
                .and_then(|s| self.cfg.space(s))
                .cloned()
            {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(
                    &space,
                ))));
            }
        }
        match act {
            Some(TabAct::Overview(sid)) => {
                self.tabs.insert(sid, None);
            }
            Some(TabAct::Show(t)) => {
                let sid = t.split('/').next().unwrap_or_default().to_string();
                self.tabs.insert(sid, Some(t.clone()));
                if let Some(s) = self.sessions.get_mut(&t) {
                    s.want_focus = true;
                }
            }
            Some(TabAct::Close(t)) if self.web.has(&t) => {
                self.web.close(&t);
                let sid = t.split('/').next().unwrap_or_default().to_string();
                if self.tabs.get(&sid).cloned().flatten().as_deref() == Some(t.as_str()) {
                    self.tabs.insert(sid, None);
                }
                self.save_ui_state();
            }
            Some(TabAct::Close(t)) => {
                // × : a finished tab closes; a running one is stopped first (Ctrl+C, then force)
                if self.temp_consoles.contains(&t)
                    || self.sessions.get(&t).is_some_and(|s| s.exited())
                {
                    self.close_tab(&t);
                } else {
                    self.stop(&t);
                    self.close_when_done.insert(t);
                }
            }
            Some(TabAct::Start(t)) => self.start(&t, false),
            None => {}
        }
    }

    /// Claude Code panes: the pane's color and the session's `/color` follow each other.
    /// Claude → pane: the session file says so, the pane's color is saved. Pane → Claude:
    /// `/color <nearest>` is typed in once Claude is idle and nothing is typed on its line.
    /// Which agents are at work and which finished, for their tabs: printing for a second
    /// or more = at work; quiet again after 3+ seconds of work = done, until you type into it.
    fn track_work(&mut self) {
        let now = Instant::now();
        let mut seen = HashSet::new();
        for (t, sess) in &self.sessions {
            let agent = self
                .cfg
                .pane_at(t)
                .is_some_and(|p| p.agent.is_some() || p.kind == PaneKind::Agent);
            if !agent || sess.exited() {
                continue;
            }
            seen.insert(t.clone());
            let act = &sess.activity;
            // a program that reports its own status (OSC 7501) is taken at its word
            if let Some(st) = act.status.lock().ok().and_then(|s| *s) {
                use osc_notify::State;
                match st {
                    State::Working => {
                        self.work.insert(t.clone(), Work::Busy);
                    }
                    State::Done | State::Idle | State::Blocked => {
                        if self.work.get(t) == Some(&Work::Busy) {
                            self.work.insert(t.clone(), Work::Done(act.now()));
                        }
                    }
                }
                if let Some(Work::Done(at)) = self.work.get(t) {
                    if act.input_after(*at) {
                        self.work.remove(t);
                    }
                }
                continue;
            }
            let idle = act.idle_for();
            if idle < Duration::from_millis(1500) && act.age() > Duration::from_secs(2) {
                let since = *self.work_since.entry(t.clone()).or_insert(now);
                if now.duration_since(since) >= Duration::from_secs(1) {
                    self.work.insert(t.clone(), Work::Busy);
                }
            } else if idle >= Duration::from_secs(3) {
                if let Some(since) = self.work_since.remove(t) {
                    let worked = now.duration_since(since).saturating_sub(idle);
                    if worked >= Duration::from_secs(3) {
                        self.work.insert(t.clone(), Work::Done(act.now()));
                    } else if self.work.get(t) == Some(&Work::Busy) {
                        self.work.remove(t);
                    }
                }
            }
            // you typed into it after it finished: no more check
            if let Some(Work::Done(at)) = self.work.get(t) {
                if act.input_after(*at) {
                    self.work.remove(t);
                }
            }
        }
        self.work.retain(|t, _| seen.contains(t));
        self.work_since.retain(|t, _| seen.contains(t));
    }

    /// What a task's consoles are doing, for its row.
    fn task_state(&self, s: &Space) -> tasks_ui::TaskState {
        use tasks_ui::TaskState;
        let prefix = format!("{}/", s.id);
        if self.attention.keys().any(|t| t.starts_with(&prefix)) {
            return TaskState::NeedsYou;
        }
        let live: Vec<_> = self
            .sessions
            .iter()
            .filter(|(t, sess)| t.starts_with(&prefix) && !sess.exited())
            .collect();
        if live.is_empty() {
            TaskState::Idle
        } else if live
            .iter()
            .any(|(_, sess)| sess.activity.idle_for() < Duration::from_secs(2))
        {
            TaskState::Working
        } else if live.iter().any(|(t, _)| {
            t.split_once('/')
                .and_then(|(_, p)| s.pane(p))
                .is_some_and(|p| p.agent.is_some())
        }) {
            TaskState::Done
        } else {
            TaskState::Running
        }
    }

    /// The New task dialog for a space (a note when its folder isn't a git repo).
    fn open_new_task(&mut self, id: &str) {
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
            Ok(d) => self.tasks.new = Some(d),
            Err(e) => self.note(e, true),
        }
    }

    /// Create the task from the dialog, start what it asked for, type the first message.
    fn create_task(&mut self) {
        let Some(mut d) = self.tasks.new.take() else {
            return;
        };
        let mut c = self.cfg.clone();
        let repo_path = d.repos.get(d.repo).map(|(_, p)| p.display().to_string());
        let made = agentdeck_core::task::create(
            &mut c,
            &agentdeck_core::task::NewTask {
                parent: &d.parent,
                name: &d.name,
                from: d.base_branch(),
                starter: d.starter,
                shell: d.shell,
                account: d.account.as_deref(),
                repo: repo_path.as_deref(),
            },
        );
        let id = match made {
            Ok(id) => id,
            Err(e) => {
                d.error = Some(format!("{e:#}"));
                self.tasks.new = Some(d);
                return;
            }
        };
        if let Err(p) = self.save_config(c) {
            self.note(format!("task not saved: {}", p.join("; ")), true);
            return;
        }
        self.select(&id);
        self.start(&id, false);
        let agent = self
            .cfg
            .space(&id)
            .and_then(|s| s.panes.iter().find(|p| p.agent.is_some()))
            .map(|p| format!("{id}/{}", p.id));
        if let (Some(t), Some(h)) = (agent, self.home.clone()) {
            self.tabs.insert(id.clone(), Some(t.clone()));
            let prompt = d.prompt.trim().to_string();
            if !prompt.is_empty() {
                let results = self.tasks.results.clone();
                std::thread::spawn(move || {
                    use agentdeck_core::console;
                    let r =
                        console::wait(&h.dir, &t, Duration::from_secs(3), Duration::from_secs(90))
                            .and_then(|_| console::send(&h.dir, &t, &prompt, true));
                    if let Err(e) = r {
                        if let Ok(mut v) = results.lock() {
                            v.push((format!("{t}: the first message wasn't sent ({e:#})"), true));
                        }
                    }
                });
            }
        }
        self.tasks.stale();
        self.note(format!("task {id} created"), false);
    }

    fn task_action(&mut self, id: &str, a: TaskAct) {
        use tasks_ui::{Confirm, ConfirmKind};
        let Some(s) = self.cfg.space(id).cloned() else {
            return;
        };
        let Some(info) = s.task.clone() else { return };
        let folder = agentdeck_core::task::folder_of(&s).unwrap_or_default();
        match a {
            TaskAct::Code => {
                let ed = self.cfg.settings.editor.clone();
                match agentdeck_core::editors::open(&ed, Some(&folder), None, None) {
                    Ok(said) => self.note(said, false),
                    Err(e) => {
                        let _ = std::process::Command::new("explorer").arg(&folder).spawn();
                        self.note(format!("{e:#}: opened the folder instead"), false);
                    }
                }
            }
            TaskAct::Merge => {
                self.tasks.confirm = Some(Confirm {
                    kind: ConfirmKind::Merge,
                    task: id.into(),
                    title: format!("Merge {} into {}?", info.branch, info.base),
                    text: format!(
                        "Its commits go into {} in the repo's folder, then the task's folder and \
                         branch are removed and its consoles close. Work not committed yet stops \
                         the merge, and so do conflicts (nothing is changed then).",
                        info.base
                    ),
                });
            }
            TaskAct::Discard => {
                let (dirty, commits) =
                    agentdeck_core::task::discard_loses(&self.cfg, id).unwrap_or((0, 0));
                let lose = match (dirty, commits) {
                    (0, 0) => "Nothing in it is lost: it has no changes.".to_string(),
                    (d, c) => format!(
                        "This throws away {d} changed file(s) and {c} commit(s) not merged. It can't be undone."
                    ),
                };
                self.tasks.confirm = Some(Confirm {
                    kind: ConfirmKind::Discard,
                    task: id.into(),
                    title: format!("Discard {}?", s.display_name()),
                    text: format!(
                        "Its folder and its branch {} are deleted and its consoles close. {lose}",
                        info.branch
                    ),
                });
            }
            TaskAct::Pr => {
                let (cfg, id, results) =
                    (self.cfg.clone(), id.to_string(), self.tasks.results.clone());
                self.note(
                    format!("pushing {} and opening a pull request…", info.branch),
                    false,
                );
                std::thread::spawn(move || {
                    let r = agentdeck_core::task::push_and_pr(&cfg, &id);
                    if let Ok(mut v) = results.lock() {
                        v.push(match r {
                            Ok(url) => (format!("pull request: {url}"), false),
                            Err(e) => (format!("{e:#}"), true),
                        });
                    }
                });
            }
            TaskAct::Console => {
                if s.pane("shell").is_none() {
                    let sid = id.to_string();
                    self.edit(|c| {
                        if let Some(sp) = c.space_mut(&sid) {
                            sp.panes.push(Pane {
                                id: "shell".into(),
                                ..Default::default()
                            });
                        }
                    });
                }
                self.start(&format!("{id}/shell"), false);
            }
        }
    }

    /// Merge or discard, after the confirmation: close its consoles, then do the git work
    /// off the UI thread (the window picks up the saved config).
    fn run_task_op(&mut self, c: tasks_ui::Confirm) {
        let prefix = format!("{}/", c.task);
        let open: Vec<String> = self
            .sessions
            .keys()
            .filter(|t| t.starts_with(&prefix))
            .cloned()
            .collect();
        for t in open {
            self.close_tab(&t);
        }
        if self.selected.as_deref() == Some(c.task.as_str()) {
            self.selected = self
                .cfg
                .space(&c.task)
                .and_then(|s| s.parent())
                .map(String::from);
        }
        let Some(h) = self.home.clone() else { return };
        let results = self.tasks.results.clone();
        self.note(
            match c.kind {
                tasks_ui::ConfirmKind::Merge => "merging…",
                tasks_ui::ConfirmKind::Discard => "discarding…",
            },
            false,
        );
        std::thread::spawn(move || {
            // the closed consoles let go of the folder a moment later
            let mut last = String::new();
            for attempt in 0..6 {
                std::thread::sleep(Duration::from_millis(if attempt == 0 { 600 } else { 900 }));
                let Ok(mut cfg) = h.load() else { continue };
                let r = match c.kind {
                    tasks_ui::ConfirmKind::Merge => agentdeck_core::task::merge(&mut cfg, &c.task),
                    tasks_ui::ConfirmKind::Discard => {
                        agentdeck_core::task::discard(&mut cfg, &c.task)
                    }
                };
                match r {
                    Ok(msg) => {
                        let saved = h.save(&cfg).map(|_| msg).map_err(|e| format!("{e:#}"));
                        if let Ok(mut v) = results.lock() {
                            v.push(match saved {
                                Ok(m) => (m, false),
                                Err(e) => (e, true),
                            });
                        }
                        return;
                    }
                    Err(e) => {
                        last = format!("{e:#}");
                        // only a folder still in use is worth another try
                        let busy = last.contains("Permission denied")
                            || last.contains("being used")
                            || last.contains("Invalid argument")
                            || last.contains("failed to delete");
                        if !busy {
                            break;
                        }
                    }
                }
            }
            if let Ok(mut v) = results.lock() {
                v.push((last, true));
            }
        });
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

    /// The panes of one space as a board: open consoles by state, the ones not running in the last column.
    fn space_board(&mut self, ui: &mut egui::Ui, space: &Space, space_color: Color32) {
        let prefix = format!("{}/", space.id);
        let items = self.inbox_items();
        let mine: Vec<&InboxItem> = items
            .iter()
            .filter(|i| i.target.starts_with(&prefix))
            .collect();
        let stopped: Vec<StoppedPane> = space
            .panes
            .iter()
            .filter(|p| !self.sessions.contains_key(&format!("{prefix}{}", p.id)))
            .map(|p| {
                let what = match (&p.forward, &p.agent, &p.command) {
                    (Some(f), _, _) => format!("forward localhost:{}", f.local),
                    (None, Some(a), _) => format!("{:?} agent", a.kind).to_lowercase(),
                    (None, None, Some(c)) => c.join(" "),
                    _ => "shell".into(),
                };
                StoppedPane {
                    target: format!("{prefix}{}", p.id),
                    name: p.display_name().to_string(),
                    what,
                    color: theme::hex(p.color.as_deref()).unwrap_or(space_color),
                }
            })
            .collect();
        let repo_lines = self.repo_lines();
        match board_columns(ui, &mine, &stopped, &repo_lines) {
            Some(BoardPick::Open(t)) => self.show_console(&t),
            Some(BoardPick::Start(t)) => self.start(&t, false),
            None => {}
        }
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

    /// The board: every open console (agents, by default) as a card in the column of its state.
    fn board_view(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Board").size(theme::fs(20.0)).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::glass::action(ui, egui::Button::new("Back to the spaces"), None).clicked()
                {
                    self.board_open = false;
                }
                ui.checkbox(&mut self.board_agents_only, "Only agents")
                    .on_hover_text("Off: every console, servers and shells too");
            });
        });
        ui.label(
            RichText::new(
                "Every open console by what it needs from you. Click a card to go to it.",
            )
            .small()
            .color(theme::muted()),
        );
        ui.add_space(10.0);
        let items = self.inbox_items();
        let shown: Vec<&InboxItem> = items
            .iter()
            .filter(|i| !self.board_agents_only || i.agent)
            .collect();
        if shown.is_empty() {
            ui.add_space(30.0);
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new(if self.board_agents_only {
                        "No agent is open. Start one from a space, or turn off \"Only agents\"."
                    } else {
                        "No console is open."
                    })
                    .color(theme::muted()),
                );
            });
            return;
        }
        let repo_lines = self.repo_lines();
        if let Some(BoardPick::Open(t)) = board_columns(ui, &shown, &[], &repo_lines) {
            self.board_open = false;
            self.show_console(&t);
        }
    }

    /// Every open console, for the inbox: the ones waiting for you first, then the ones
    /// printing, then quiet ones (longest quiet last), then the ended ones.
    fn inbox_items(&self) -> Vec<InboxItem> {
        let mut v: Vec<InboxItem> = self
            .sessions
            .iter()
            .map(|(t, sess)| {
                let (sp, p) = t
                    .split_once('/')
                    .and_then(|(s, p)| self.cfg.space(s).map(|sp| (sp, sp.pane(p))))
                    .map(|(sp, p)| (Some(sp), p))
                    .unwrap_or((None, None));
                let name = p
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(t));
                let space = sp.map(|s| s.display_name().to_string()).unwrap_or_default();
                let color = p
                    .and_then(|p| p.color.as_deref())
                    .or(sp.and_then(|s| s.color.as_deref()))
                    .and_then(|c| theme::hex(Some(c)))
                    .unwrap_or_else(theme::muted);
                let act = &sess.activity;
                let quiet = act.idle_for();
                let (group, what) = if let Some(w) = self.attention.get(t) {
                    (Inbox::NeedsYou, w.trim_start_matches("· ").to_string())
                } else if sess.exited() {
                    let w = match act.exit_code() {
                        Some(0) | None => "finished".to_string(),
                        Some(c) => format!("stopped with an error ({c})"),
                    };
                    (Inbox::Ended, w)
                } else if quiet < Duration::from_secs(2) {
                    (Inbox::Working, "printing".to_string())
                } else {
                    (Inbox::Quiet, format!("quiet {}", short_age(quiet)))
                };
                InboxItem {
                    agent: p.is_some_and(|p| p.agent.is_some()),
                    target: t.clone(),
                    name,
                    space,
                    color,
                    group,
                    what,
                    quiet,
                }
            })
            .collect();
        v.sort_by(|a, b| {
            a.group
                .cmp(&b.group)
                .then(a.quiet.cmp(&b.quiet))
                .then(a.target.cmp(&b.target))
        });
        v
    }

    /// Consoles the host runs that have no tab here (started with `agentdeck console start`,
    /// or by an agent): open a tab for each, every couple of seconds. A tab whose console
    /// ended and was started again from outside switches to the new one.
    fn adopt_consoles(&mut self) {
        if self.adopt_at.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.adopt_at = Instant::now();
        self.save_open();
        let Some(h) = self.home.clone() else { return };
        self.link_down = self
            .running
            .keys()
            .filter(|t| h.link_down_marker(t).is_some_and(|m| m.exists()))
            .cloned()
            .collect();
        let listed = self
            .host_listed
            .lock()
            .map(|l| l.clone())
            .unwrap_or_default();
        for c in &listed {
            if let Some(at) = SystemTime::now().checked_sub(Duration::from_millis(c.age_ms)) {
                // keep the first answer: later ones only differ by rounding
                let e = self.console_started.entry(c.target.clone()).or_insert(at);
                if c.age_ms < 5_000 {
                    *e = at; // started again
                }
            }
        }
        // tabs whose connection broke: back to the console if it still runs, else ended
        let lost: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.lost())
            .map(|(t, _)| t.clone())
            .collect();
        for t in lost {
            match listed.iter().find(|c| c.target == t) {
                // another window watches it now: wait until it lets go
                Some(c) if c.exit.is_none() && c.shown => {}
                Some(c) if c.exit.is_none() => {
                    match terminal::Session::hosted(&self.ctx, &h.dir, &t, None) {
                        Ok(mut sess) => {
                            sess.want_focus = false;
                            if let Some(old) = self.sessions.get(&t) {
                                sess.cwd = old.cwd.clone();
                            }
                            self.sessions.insert(t.clone(), sess);
                            self.note(format!("{t}: lost its console, connected again"), false);
                        }
                        Err(e) => self.note(format!("{t}: {e:#}"), true),
                    }
                }
                _ => {
                    if let Some(s) = self.sessions.get(&t) {
                        s.mark_ended();
                    }
                }
            }
        }
        for c in listed {
            let restarted =
                c.exit.is_none() && self.sessions.get(&c.target).is_some_and(|s| s.exited());
            if c.shown || (self.sessions.contains_key(&c.target) && !restarted) {
                continue;
            }
            match terminal::Session::hosted(&self.ctx, &h.dir, &c.target, None) {
                Ok(mut sess) => {
                    sess.want_focus = false;
                    self.sessions.insert(c.target.clone(), sess);
                    self.exit_seen.remove(&c.target);
                    self.crash_seen.remove(&c.target);
                    self.attention.remove(&c.target);
                    self.agent_notified.remove(&c.target);
                    self.work.remove(&c.target);
                    self.quiet_until
                        .insert(c.target.clone(), Instant::now() + QUIET_AFTER_PICKUP);
                    if c.exit.is_some() {
                        // it had ended already (while the window was closed, or stopped by
                        // the person before a restart): its tab comes back to show why, but
                        // its end isn't news, so it doesn't ask for a look
                        self.exit_seen.insert(c.target.clone());
                        self.crash_seen.insert(c.target.clone());
                        self.note(
                            format!("{}: ended earlier, its tab is back", c.target),
                            false,
                        );
                    } else {
                        self.note(
                            format!(
                                "{}: {} from the command line",
                                c.target,
                                if restarted { "restarted" } else { "started" }
                            ),
                            false,
                        );
                    }
                }
                Err(e) => self.note(format!("{}: {e:#}", c.target), true),
            }
        }
    }

    fn sync_claude_colors(&mut self) {
        let mut repaint: Vec<(String, String, &'static str)> = Vec::new();
        let targets: Vec<String> = self.sessions.keys().cloned().collect();
        for t in &targets {
            let Some((sid, pid)) = t.split_once('/') else {
                continue;
            };
            // a console of the host: wait until its real start time is known (a reopened
            // window attaches later; its session file is older than the tab)
            if self.sessions.get(t).is_some_and(|s| s.is_hosted())
                && !self.console_started.contains_key(t)
            {
                continue;
            }
            let Some(space) = self.cfg.space(sid) else {
                continue;
            };
            let Some(pane) = space.pane(pid) else {
                continue;
            };
            let codex = pane
                .agent
                .as_ref()
                .filter(|a| a.kind == AgentKind::Codex && pane.remote.is_none());
            if let (Some(agent), Some(sess)) = (codex, self.sessions.get(t)) {
                if sess.exited() {
                    self.codex_watch.remove(t);
                } else if !self.codex_watch.contains_key(t) {
                    let cwd = match &sess.cwd {
                        Some(c) if !c.as_os_str().is_empty() => Some(c.clone()),
                        _ => launch::resolve(&self.cfg, sid, pid).ok().map(|s| s.cwd),
                    };
                    if let Some(cwd) = cwd {
                        let since = self.console_started.get(t).copied().unwrap_or_else(|| {
                            SystemTime::now()
                                .checked_sub(sess.activity.age())
                                .unwrap_or_else(SystemTime::now)
                        });
                        // the Codex login of the pane's account keeps its sessions in its own folder
                        let home = launch::resolve(&self.cfg, sid, pid)
                            .ok()
                            .and_then(|s| s.env.get("CODEX_HOME").cloned())
                            .map(PathBuf::from);
                        self.codex_watch.insert(
                            t.clone(),
                            codex_usage::Watch::start(cwd, agent.resume.clone(), since, home),
                        );
                    }
                }
                continue;
            }
            let claude = pane
                .agent
                .as_ref()
                .filter(|a| matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude));
            let Some(agent) = claude.filter(|_| pane.remote.is_none()) else {
                continue;
            };
            let Some(sess) = self.sessions.get(t) else {
                continue;
            };
            if sess.exited() {
                self.claude_watch.remove(t);
                self.color_sync.remove(t);
                continue;
            }
            let effective = pane.color.clone().or_else(|| space.color.clone());
            // a pane that resumes a session: whether that session already has the color can only
            // be known once its file is found
            let resuming = agent.resume.is_some() || self.resumed.contains_key(t);
            if !self.claude_watch.contains_key(t) {
                let cwd = match &sess.cwd {
                    Some(c) if !c.as_os_str().is_empty() => c.clone(),
                    _ => match launch::resolve(&self.cfg, sid, pid) {
                        Ok(s) => s.cwd,
                        Err(_) => continue,
                    },
                };
                let since = self.console_started.get(t).copied().unwrap_or_else(|| {
                    SystemTime::now()
                        .checked_sub(sess.activity.age())
                        .unwrap_or_else(SystemTime::now)
                });
                self.claude_watch.insert(
                    t.clone(),
                    claude_color::Watch::start(
                        cwd,
                        agent
                            .resume
                            .clone()
                            .or_else(|| self.resumed.get(t).cloned())
                            .or_else(|| {
                                // kept over a restart of this window: the session it had then
                                (since < self.opened)
                                    .then(|| self.claude_ids.get(t).cloned())
                                    .flatten()
                            }),
                        since,
                    ),
                );
                // on start the pane's color wins (unless the session has it already)
                self.color_sync.insert(
                    t.clone(),
                    ColorSync {
                        pending: effective
                            .as_deref()
                            .and_then(claude_color::nearest)
                            .map(String::from),
                        pane_seen: effective.clone(),
                        started: Some(Instant::now()),
                        ..Default::default()
                    },
                );
            }
            let (Some(w), Some(st)) = (self.claude_watch.get(t), self.color_sync.get_mut(t)) else {
                continue;
            };
            let claude_now = w.color();
            if st.typed_at.is_none()
                && w.ready()
                && claude_now.is_some()
                && claude_now == st.pending
            {
                st.pending = None; // the session has that color already
            }
            if w.changes() != st.changes {
                // /color in Claude
                st.changes = w.changes();
                if let Some(c) = claude_now.clone() {
                    let ours = st.typed_at.is_some() && st.pending.as_deref() == Some(c.as_str());
                    st.pending = None;
                    st.typed_at = None;
                    st.entered = false;
                    let same =
                        effective.as_deref().and_then(claude_color::nearest) == Some(c.as_str());
                    if !ours && !same {
                        if let Some(hex) = claude_color::hex_of(&c) {
                            repaint.push((sid.to_string(), pid.to_string(), hex));
                            st.pane_seen = Some(hex.to_string());
                        }
                    }
                }
            } else if effective != st.pane_seen {
                // the pane's color changed here
                st.pane_seen = effective.clone();
                if let Some(n) = effective.as_deref().and_then(claude_color::nearest) {
                    if claude_now.as_deref() != Some(n) {
                        st.pending = Some(n.to_string());
                        st.typed_at = None;
                        st.entered = false;
                    }
                }
            }
            if let Some(n) = st.pending.clone() {
                // a resumed session whose file can't be found (yet): its color is unknown, so typing
                // /color could repeat what it already has. Wait for it, and give up after a while.
                if resuming && !w.ready() {
                    if st
                        .started
                        .is_some_and(|s| s.elapsed() > Duration::from_secs(30))
                    {
                        st.pending = None;
                    }
                    continue;
                }
                let act = &sess.activity;
                // Claude asking something (trust this folder?, a permission): an Enter
                // now would answer it, so wait
                let asking = || {
                    let tail = sess.recent_text(30).to_ascii_lowercase();
                    tail.contains("enter to confirm")
                        || tail.contains("esc to cancel")
                        || tail.contains("trust this folder")
                };
                match st.typed_at {
                    None if act.age() > Duration::from_secs(4)
                        && act.idle_for() > Duration::from_millis(1500)
                        && !sess.line_dirty
                        && !sess.exited()
                        && !asking() =>
                    {
                        sess.write(format!("/color {n}"));
                        st.typed_at = Some(Instant::now());
                    }
                    Some(at) if !st.entered && at.elapsed() > Duration::from_millis(400) => {
                        sess.write("\r");
                        st.entered = true;
                    }
                    // no sign of it in the session: don't try again and again
                    Some(at) if at.elapsed() > Duration::from_secs(15) => {
                        st.pending = None;
                        st.typed_at = None;
                        st.entered = false;
                    }
                    _ => {}
                }
            }
        }
        self.claude_watch
            .retain(|t, _| self.sessions.contains_key(t));
        self.codex_watch
            .retain(|t, _| self.sessions.contains_key(t));
        self.color_sync.retain(|t, _| self.sessions.contains_key(t));
        if !repaint.is_empty() {
            let mut c = self.cfg.clone();
            for (sid, pid, hex) in &repaint {
                if let Some(p) = c
                    .spaces
                    .iter_mut()
                    .find(|s| s.id == *sid)
                    .and_then(|s| s.panes.iter_mut().find(|p| p.id == *pid))
                {
                    p.color = Some(hex.to_string());
                }
            }
            if let Err(e) = self.save_config(c) {
                self.note(
                    format!("Couldn't save the pane's color: {}", e.join("; ")),
                    true,
                );
            }
        }
    }

    /// A choice from a tab's right-click menu.
    fn tab_menu(&mut self, sid: &str, t: &str, m: TabMenu) {
        match m {
            TabMenu::PhoneMute => {
                let t = t.to_string();
                self.edit(|c| {
                    let mute = &mut c.settings.phone.mute;
                    if let Some(i) = mute.iter().position(|m| *m == t) {
                        mute.remove(i);
                    } else {
                        mute.push(t.clone());
                    }
                });
            }
            TabMenu::Find => {
                if let Some(s) = self.sessions.get_mut(t) {
                    s.open_find();
                }
            }
            TabMenu::PopOut => {
                self.popped.insert(t.to_string());
            }
            TabMenu::Save => {
                let Some(text) = self.sessions.get(t).map(|s| s.all_text()) else {
                    return;
                };
                let file = rfd::FileDialog::new()
                    .set_title("Save the console's output")
                    .set_file_name(format!("{}.txt", t.replace('/', "-")))
                    .add_filter("Text", &["txt", "log"])
                    .save_file();
                if let Some(f) = file {
                    match std::fs::write(&f, text) {
                        Ok(()) => self.note(format!("Saved {}", f.display()), false),
                        Err(e) => self.note(format!("Couldn't save {}: {e}", f.display()), true),
                    }
                }
            }
            TabMenu::Rename => {
                let name = self
                    .cfg
                    .pane_at(t)
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_default();
                self.renaming = Some((t.to_string(), name, true));
            }
            TabMenu::Restart => {
                // end it right away and start it again in the same tab
                if let Some(s) = self.sessions.remove(t) {
                    s.close();
                }
                self.close_when_done.remove(t);
                self.start(t, false);
            }
            TabMenu::CloseOthers => {
                let others: Vec<String> = self
                    .sessions
                    .keys()
                    .filter(|k| k.starts_with(&format!("{sid}/")) && k.as_str() != t)
                    .cloned()
                    .collect();
                for o in others {
                    // as × does: a finished one closes, a running one is stopped first
                    if self.sessions.get(&o).is_some_and(|s| s.exited()) {
                        self.close_tab(&o);
                    } else {
                        self.stop(&o);
                        self.close_when_done.insert(o);
                    }
                }
                self.tabs.insert(sid.to_string(), Some(t.to_string()));
            }
            TabMenu::BroadcastAll => {
                let all: HashSet<String> = self
                    .sessions
                    .iter()
                    .filter(|(k, s)| k.starts_with(&format!("{sid}/")) && !s.exited())
                    .map(|(k, _)| k.clone())
                    .collect();
                self.broadcast.insert(sid.to_string(), all);
            }
            TabMenu::BroadcastToggle => {
                let m = self.broadcast.entry(sid.to_string()).or_default();
                if !m.remove(t) {
                    m.insert(t.to_string());
                }
            }
            TabMenu::BroadcastStop => {
                self.broadcast.remove(sid);
            }
        }
    }

    /// Move a pane (a tab's console) to another space: its definition goes to the other space and
    /// the console, if it was running, is stopped and started again there.
    fn move_console(&mut self, t: &str, to: &str) {
        let Some((from, pane)) = t.split_once('/') else {
            return;
        };
        let mut c = self.cfg.clone();
        let id = match c.move_pane(from, pane, to) {
            Ok(id) => id,
            Err(e) => {
                self.note(e, true);
                return;
            }
        };
        let was_running = self.running.contains_key(t);
        // what belongs to the pane goes with it (saving forgets the old name's)
        let carried = (
            self.claude_ids.get(t).cloned(),
            self.font_zoom.get(t).copied(),
        );
        if self.save_config(c).is_err() {
            return; // the reasons are shown
        }
        let new_t = format!("{to}/{id}");
        if let Some(sid) = carried.0 {
            self.claude_ids.insert(new_t.clone(), sid);
            if let Some(h) = &self.home {
                write_state(
                    &h.dir,
                    "claude_sessions.json",
                    &serde_json::to_value(&self.claude_ids).unwrap_or_default(),
                );
            }
        }
        if let Some(z) = carried.1 {
            self.font_zoom.insert(new_t, z);
        }
        if was_running {
            self.stop(t);
            self.close_when_done.insert(t.to_string());
        } else if self.sessions.contains_key(t) {
            self.close_tab(t);
        }
        // nothing in the old space may keep pointing at the old name: its own window, its place
        // in a split, its tab, typing into several consoles
        self.popped.remove(t);
        if let Some(l) = self.splits.get_mut(from) {
            split::remove(l, t);
            if split::count(l) < 2 {
                self.splits.remove(from);
            }
        }
        if self.tabs.get(from).cloned().flatten().as_deref() == Some(t) {
            self.tabs.insert(from.to_string(), None);
        }
        if let Some(b) = self.broadcast.get_mut(from) {
            b.remove(t);
        }
        let new = format!("{to}/{id}");
        self.select(to);
        if was_running {
            self.start(&new, false);
        }
        self.note(format!("moved to {to}"), false);
    }

    /// The consoles that are in a window of their own, one OS window each (any monitor). Closing
    /// the window puts the console back in its tab.
    fn popout_windows(&mut self, ctx: &egui::Context) {
        for t in self.popped.clone() {
            let space = self.cfg.space_of(&t).cloned();
            let Some(space) = space.filter(|_| self.sessions.contains_key(&t)) else {
                self.popped.remove(&t);
                continue;
            };
            let pane = t.split_once('/').and_then(|(_, p)| space.pane(p)).cloned();
            let title = format!(
                "{} · {}",
                pane.as_ref()
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(&t)),
                space.display_name()
            );
            let color = pane
                .as_ref()
                .and_then(|p| theme::hex(p.color.as_deref()))
                .or_else(|| theme::hex(space.color.as_deref()))
                .unwrap_or(theme::accent());
            let mut builder = egui::ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([900.0, 600.0])
                .with_min_inner_size([360.0, 240.0]);
            // dragged out: where it was let go (only when the window is made)
            if let Some(at) = self.popped_at.remove(&t) {
                builder = builder.with_position(at);
            }
            let mut back = false;
            ctx.show_viewport_immediate(
                egui::ViewportId::from_hash_of(("agentdeck-popout", &t)),
                builder,
                |ctx, _class| {
                    if ctx.input(|i| i.viewport().close_requested()) {
                        back = true;
                    }
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new().fill(theme::panel()).inner_margin(8))
                        .show(ctx, |ui| {
                            self.console(ui, &space, &t, color);
                        });
                },
            );
            if back {
                self.popped.remove(&t);
                if let Some(s) = self.sessions.get_mut(&t) {
                    s.want_focus = true;
                }
            }
        }
    }

    fn close_tab(&mut self, t: &str) {
        self.popped.remove(t);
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

    /// One console filling `ui`: the theme's colors and the pane's font, framed in its color.
    fn console(&mut self, ui: &mut egui::Ui, space: &Space, t: &str, color: Color32) {
        // in its own window: here only a note, and a way back (the window shows it)
        if self.popped.contains(t) && ui.ctx().viewport_id() == egui::ViewportId::ROOT {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("This console is open in its own window.").color(theme::muted()),
                );
                ui.add_space(6.0);
                if crate::glass::action(ui, egui::Button::new("Bring it back to this tab"), None)
                    .clicked()
                {
                    self.popped.remove(t);
                }
            });
            return;
        }
        let mut colors = self.theme.colors.terminal.clone();
        // a terminal on the page color blends into the panel, without a box around it
        if colors
            .background
            .eq_ignore_ascii_case(&self.theme.colors.bg)
        {
            colors.background = theme::to_hex(theme::panel());
        }
        let pane = t.split_once('/').and_then(|(_, p)| space.pane(p)).cloned();
        let size = pane
            .as_ref()
            .and_then(|p| p.font_size)
            .or(space.font_size)
            // while the theme editor is open, its draft size previews live
            .unwrap_or(match &self.editor {
                Some(editor::Editor::Theme(d)) => d.draft.font.mono.size,
                _ => self.theme.font.mono.size,
            });
        // Ctrl+wheel over the console sizes its font (egui reports it as a zoom)
        if self.cfg.settings.ctrl_wheel_zoom && ui.rect_contains_pointer(ui.max_rect()) {
            let z = ui.input(|i| i.zoom_delta());
            if z != 1.0 {
                self.zoom_console(t, z);
            }
        }
        let size = (size * self.font_zoom.get(t).copied().unwrap_or(1.0) * 2.0).round() / 2.0;
        let pane_color = pane
            .as_ref()
            .and_then(|p| theme::hex(p.color.as_deref()))
            .unwrap_or(color);
        // typing into several consoles: say so above each of them
        let members: Vec<String> = self
            .broadcast
            .get(&space.id)
            .filter(|m| m.len() > 1 && m.contains(t))
            .map(|m| m.iter().filter(|o| *o != t).cloned().collect())
            .unwrap_or_default();
        if !members.is_empty() {
            let mut stop = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "⚠ What you type here also goes to {} other console{}",
                        members.len(),
                        if members.len() == 1 { "" } else { "s" }
                    ))
                    .color(theme::attention()),
                );
                stop = crate::kit::small_button(ui, "Stop").clicked();
            });
            if stop {
                self.broadcast.remove(&space.id);
            }
        }
        let closing = self.close_when_done.contains(t);
        let area = ui.available_rect_before_wrap();
        if let Some(sess) = self.sessions.get_mut(t) {
            sess.files_in_editor = self.cfg.settings.open_files_in_vscode;
            if sess.editor != self.cfg.settings.editor {
                sess.editor = self.cfg.settings.editor.clone();
            }
            // relative paths in its output (for Ctrl+click) are from the pane's folder
            if sess.cwd.is_none() {
                if let Some(p) = pane.as_ref() {
                    sess.cwd = launch::resolve(&self.cfg, &space.id, &p.id)
                        .map(|s| s.cwd)
                        .ok()
                        .or_else(|| Some(Default::default()));
                }
            }
            let family = pane
                .as_ref()
                .and_then(|p| p.font.as_deref())
                .and_then(theme::pane_font_family)
                .unwrap_or(egui::FontFamily::Monospace);
            sess.ui(ui, &colors, size, family, pane_color);
            if closing {
                closing_veil(ui, area);
            }
            let opened = sess.opened.take();
            let typed = sess.take_typed();
            if !typed.is_empty() {
                for o in &members {
                    if let Some(s) = self.sessions.get(o).filter(|s| !s.exited()) {
                        s.write(typed.clone());
                    }
                }
            }
            if let Some(m) = opened {
                self.note(m, false);
            }
        }
    }

    fn space_view(&mut self, ui: &mut egui::Ui) {
        let Some(sid) = self.selected.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Select or create a space").color(theme::muted()))
            });
            return;
        };
        let Some(space) = self.cfg.space(&sid).cloned() else {
            return;
        };
        let color = theme::hex(space.color.as_deref()).unwrap_or(theme::accent());
        // a browser tab in front: its own bar is the header (the space's name, folder and
        // buttons say nothing about the page)
        if let Some(t) = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.web.has(t))
        {
            self.web.draw(ui, &t);
            return;
        }

        // header: name + folder on the left; start / stop / ⋯ on the right
        ui.add_space(4.0);
        let mut act: Option<SpaceAct> = None;
        // split view from the menu: (tab, Some(side)) = split with it, (tab, None) = take it out
        let mut split_act: Option<(String, Option<split::Side>)> = None;
        let cur_tab = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.sessions.contains_key(t));
        let in_split = cur_tab
            .as_ref()
            .is_some_and(|c| self.splits.get(&sid).is_some_and(|l| split::contains(l, c)));
        // other open consoles of this space, to split with
        let split_with: Vec<(String, String)> = self
            .sessions
            .keys()
            .filter(|t| t.starts_with(&format!("{sid}/")) && Some(*t) != cur_tab.as_ref())
            .map(|t| {
                let name = space
                    .pane(&t[sid.len() + 1..])
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(t));
                (t.clone(), name)
            })
            .collect();
        let mut auto = space.startup.autostart;
        // with a terminal tab open, the header names that pane and says how it is doing
        let pane_head: Option<(String, &str, Color32)> = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.sessions.contains_key(t))
            .map(|t| {
                let name = t
                    .split_once('/')
                    .and_then(|(_, p)| space.pane(p))
                    .map(|p| p.display_name().to_string())
                    .unwrap_or_else(|| tab_fallback(&t));
                let (status, col) = if self.sessions.get(&t).is_some_and(|s| s.exited()) {
                    ("ended", theme::stopped())
                } else if self.state_of(&t) == Some(State::Running) {
                    ("running", theme::running())
                } else {
                    ("starting", theme::waiting())
                };
                (name, status, col)
            });
        let acct = self.account_of(
            &sid,
            self.tabs
                .get(&sid)
                .cloned()
                .flatten()
                .filter(|t| self.sessions.contains_key(t))
                .and_then(|t| t.split_once('/').map(|(_, p)| p.to_string()))
                .as_deref(),
        );
        let head_color = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .and_then(|t| t.split_once('/').and_then(|(_, p)| space.pane(p)).cloned())
            .and_then(|p| theme::hex(p.color.as_deref()))
            .unwrap_or(color);
        // the colour square is drawn once the name is placed: centred on the name, not on the row
        let mut name_y: Option<f32> = None;
        let mut square: Option<egui::Rect> = None;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 32.0), Sense::hover());
            square = Some(r);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let keep = ui.visuals().widgets.clone();
                chrome::flat_buttons(ui);
                glass::button(ui, None, |ui| {
                    ui.menu_button(RichText::new("⋯").size(crate::theme::fs(15.0)), |ui| {
                        // in a console tab the menu starts with that pane, then the space
                        if let Some((name, _, _)) = &pane_head {
                            if ui
                                .button(format!("Edit pane \u{201c}{name}\u{201d}"))
                                .clicked()
                            {
                                act = Some(SpaceAct::EditPane);
                            }
                            if !split_with.is_empty() {
                                for (label, side) in [
                                    ("Split right with", split::Side::Right),
                                    ("Split down with", split::Side::Bottom),
                                ] {
                                    ui.menu_button(label, |ui| {
                                        for (t, name) in &split_with {
                                            if ui.button(name).clicked() {
                                                split_act = Some((t.clone(), Some(side)));
                                            }
                                        }
                                    });
                                }
                            }
                            if in_split && ui.button("Remove from split").clicked() {
                                if let Some(c) = &cur_tab {
                                    split_act = Some((c.clone(), None));
                                }
                            }
                            ui.separator();
                            ui.label(
                                RichText::new(format!("Space: {}", space.display_name()))
                                    .small()
                                    .color(theme::muted()),
                            );
                        }
                        if ui.button("Start autostart panes only").clicked() {
                            act = Some(SpaceAct::StartAuto);
                        }
                        if ui.button("+ Add pane").clicked() {
                            act = Some(SpaceAct::NewPane);
                        }
                        if ui.button("New task…").clicked() {
                            act = Some(SpaceAct::NewTask);
                        }
                        if ui.button("Edit space").clicked() {
                            act = Some(SpaceAct::EditSpace);
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut auto, "Start when AgentDeck opens")
                            .changed()
                        {
                            act = Some(SpaceAct::Autostart);
                        }
                    })
                    .response
                });
                ui.visuals_mut().widgets = keep;
                // a terminal tab is open: the button acts on that pane
                // (Stop while it runs, Restart once it ended); the tab's × closes it.
                let open_tab = self
                    .tabs
                    .get(&sid)
                    .cloned()
                    .flatten()
                    .filter(|t| self.sessions.contains_key(t));
                if let Some(t) = &open_tab {
                    let ended = self.sessions.get(t).is_some_and(|s| s.exited());
                    if ended {
                        if glass::header_action(ui, "↻ Restart", theme::accent(), true)
                            .on_hover_text("It ended. Run it again")
                            .clicked()
                        {
                            act = Some(SpaceAct::PaneRestart);
                        }
                    } else if glass::header_action(ui, "■ Stop", theme::failed(), false)
                        .on_hover_text("Stop this pane")
                        .clicked()
                    {
                        act = Some(SpaceAct::PaneStop);
                    }
                } else {
                    let any_running = space
                        .panes
                        .iter()
                        .any(|p| self.running.contains_key(&format!("{sid}/{}", p.id)));
                    if any_running {
                        if glass::header_action(ui, "■ Stop", theme::failed(), false)
                            .on_hover_text("Stop all its panes")
                            .clicked()
                        {
                            act = Some(SpaceAct::Stop);
                        }
                    } else if glass::header_action(ui, "▸ Start", theme::running(), true)
                        .on_hover_text("Start the whole space")
                        .clicked()
                    {
                        act = Some(SpaceAct::Start);
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if let Some((name, status, col)) = &pane_head {
                        // the name gets what is left after the status; on a narrow header
                        // only the status dot stays
                        let room = ui.available_width();
                        let show_word = room > 220.0;
                        let status_w = if show_word { 90.0 } else { 22.0 };
                        ui.scope(|ui| {
                            ui.set_max_width((room - status_w).max(40.0));
                            let r = ui.add(
                                egui::Label::new(
                                    RichText::new(name).size(crate::theme::fs(15.0)).strong(),
                                )
                                .truncate(),
                            );
                            name_y = Some(r.rect.center().y);
                        });
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, *col);
                        if show_word {
                            ui.label(RichText::new(*status).color(*col).small());
                        } else {
                            resp.on_hover_text(*status);
                        }
                        if let Some((l, _)) = acct.as_ref().filter(|_| show_word && room > 420.0) {
                            account_chip(ui, l);
                        }
                    } else {
                        // only the room left of the buttons: whatever does not fit is cut, never
                        // drawn over them; the name keeps at most 60% so the rest has some room
                        let room = ui.available_rect_before_wrap();
                        ui.set_clip_rect(room.intersect(ui.clip_rect()));
                        ui.scope(|ui| {
                            ui.set_max_width((room.width() * 0.6).max(90.0).min(room.width()));
                            let r = ui.add(
                                egui::Label::new(
                                    RichText::new(space.display_name())
                                        .size(crate::theme::fs(15.0))
                                        .strong(),
                                )
                                .truncate(),
                            );
                            name_y = Some(r.rect.center().y);
                        });
                        // the account it runs as, and a note when the repo is another account's
                        if let Some((l, mismatch)) = &acct {
                            account_chip(ui, l);
                            if let Some(m) = mismatch {
                                ui.label(
                                    RichText::new("⚠ other account's repo")
                                        .small()
                                        .color(theme::attention()),
                                )
                                .on_hover_text(m.as_str());
                            }
                        }
                        // its repo: the branch, and the work not committed yet
                        if let Some((branch, c)) = self.tasks.working(&space.id) {
                            ui.label(RichText::new(branch).small().color(theme::accent()))
                                .on_hover_text("The branch checked out in this space's folder");
                            if c.files > 0 {
                                let r = ui.label(
                                    RichText::new(format!("{} changed", c.files))
                                        .small()
                                        .color(theme::muted()),
                                );
                                if c.added > 0 {
                                    ui.label(
                                        RichText::new(format!("+{}", c.added))
                                            .small()
                                            .color(theme::running()),
                                    );
                                }
                                if c.removed > 0 {
                                    ui.label(
                                        RichText::new(format!("−{}", c.removed))
                                            .small()
                                            .color(theme::failed()),
                                    );
                                }
                                r.on_hover_text("Files changed or new, not committed yet");
                            }
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(space.folder.clone().unwrap_or_else(|| "~".into()))
                                    .color(theme::muted())
                                    .small(),
                            )
                            .truncate(),
                        );
                    }
                });
            });
        });
        if let Some(r) = square {
            let y = name_y.unwrap_or(r.center().y);
            ui.painter().rect_filled(
                egui::Rect::from_center_size(egui::pos2(r.center().x, y), Vec2::splat(10.0)),
                3.0,
                if pane_head.is_some() {
                    head_color
                } else {
                    color
                },
            );
        }
        if let (Some((t, side)), Some(cur)) = (split_act, cur_tab.clone()) {
            match side {
                Some(side) => {
                    let mut l = match self.splits.get(&sid) {
                        Some(l) if split::contains(l, &cur) => l.clone(),
                        _ => vec![vec![cur.clone()]],
                    };
                    if split::insert(&mut l, &cur, &t, side) {
                        self.splits.insert(sid.clone(), l);
                    } else {
                        self.note(format!("A split shows up to {} consoles", split::MAX), true);
                    }
                }
                None => {
                    if let Some(l) = self.splits.get_mut(&sid) {
                        split::remove(l, &t);
                        // the header moves to a console still in the split
                        if let Some(next) = l.first().and_then(|c| c.first()).cloned() {
                            self.tabs.insert(sid.clone(), Some(next));
                        }
                    }
                }
            }
        }
        match act {
            Some(SpaceAct::Start) => self.start(&sid, false),
            Some(SpaceAct::StartAuto) => self.start(&sid, true),
            Some(SpaceAct::Stop) => self.stop(&sid),
            Some(SpaceAct::EditPane) => {
                if let Some(t) = self.tabs.get(&sid).cloned().flatten() {
                    if let Some(p) = t.split_once('/').and_then(|(_, p)| space.pane(p)) {
                        self.editor = Some(editor::Editor::Pane(Box::new(
                            editor::PaneDraft::edit(&space, p),
                        )));
                    }
                }
            }
            Some(SpaceAct::PaneStop) | Some(SpaceAct::PaneRestart) => {
                if let Some(t) = self.tabs.get(&sid).cloned().flatten() {
                    if matches!(act, Some(SpaceAct::PaneStop)) {
                        self.stop(&t);
                    } else {
                        if let Some(s) = self.sessions.remove(&t) {
                            s.close();
                        }
                        self.start(&t, false);
                    }
                }
            }
            Some(SpaceAct::NewPane) => {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::new_pane(
                    &space,
                ))))
            }
            Some(SpaceAct::NewTask) => self.open_new_task(&sid),
            Some(SpaceAct::EditSpace) => {
                self.editor = Some(editor::Editor::Space(Box::new(editor::SpaceDraft::edit(
                    &space,
                ))))
            }
            Some(SpaceAct::Autostart) => {
                let id = sid.clone();
                self.edit(|c| {
                    if let Some(s) = c.space_mut(&id) {
                        s.startup.autostart = auto;
                    }
                });
            }
            _ => {}
        }
        ui.add_space(6.0);
        // which tab the top bar selected
        let tab = self
            .tabs
            .get(&sid)
            .cloned()
            .flatten()
            .filter(|t| self.sessions.contains_key(t) || self.web.has(t));
        let dropped = self.split_drop.take();
        // split view: forget consoles that were closed, and a split left with one console
        if let Some(l) = self.splits.get_mut(&sid) {
            let gone: Vec<String> = l
                .concat()
                .into_iter()
                .filter(|t| !self.sessions.contains_key(t) && !self.web.has(t))
                .collect();
            for t in gone {
                split::remove(l, &t);
            }
            if split::count(l) < 2 {
                self.splits.remove(&sid);
            }
        }
        if let Some(t) = tab {
            let layout: split::Layout = match self.splits.get(&sid) {
                Some(l) if split::contains(l, &t) => l.clone(),
                _ => vec![vec![t.clone()]],
            };
            let split_on = split::count(&layout) > 1;
            let area = ui.available_rect_before_wrap();
            ui.allocate_rect(area, Sense::hover());
            // where consoles are (a drop elsewhere imports instead of typing a path)
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::unique("agentdeck-console-area"), area));
            let gap = 10.0;
            let cols = layout.len() as f32;
            let col_w = (area.width() - gap * (cols - 1.0)) / cols;
            let mut cells: Vec<(String, egui::Rect)> = Vec::new();
            for (ci, col) in layout.iter().enumerate() {
                let x = area.left() + ci as f32 * (col_w + gap);
                let rows = col.len() as f32;
                let row_h = (area.height() - gap * (rows - 1.0)) / rows;
                for (ri, t) in col.iter().enumerate() {
                    let y = area.top() + ri as f32 * (row_h + gap);
                    cells.push((
                        t.clone(),
                        egui::Rect::from_min_size(egui::pos2(x, y), Vec2::new(col_w, row_h)),
                    ));
                }
            }
            let (ptr, pressed) =
                ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed()));
            for (t, cell) in &cells {
                let mut cui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(*cell)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                if self.web.has(t) {
                    self.web.draw(&mut cui, t);
                } else {
                    self.console(&mut cui, &space, t, color);
                }
                if split_on {
                    // the pane's name sits on the top edge of its frame
                    let name = t
                        .split_once('/')
                        .and_then(|(_, p)| space.pane(p))
                        .map(|p| p.display_name().to_string())
                        .unwrap_or_else(|| tab_fallback(t));
                    let focused = Some(t) == self.tabs.get(&sid).and_then(|x| x.as_ref());
                    let g = ui.painter().layout_no_wrap(
                        name,
                        egui::FontId::proportional(crate::theme::fs(12.5)),
                        if focused {
                            theme::text()
                        } else {
                            theme::muted()
                        },
                    );
                    let at = egui::pos2(cell.left() + 16.0, cell.top() - g.size().y / 2.0);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            at - Vec2::new(5.0, 0.0),
                            g.size() + Vec2::new(10.0, 0.0),
                        ),
                        3.0,
                        theme::panel(),
                    );
                    ui.painter().galley(at, g, theme::text());
                    // clicking a console makes it the one the header and keys go to
                    if pressed && ptr.is_some_and(|p| cell.contains(p)) {
                        self.tabs.insert(sid.clone(), Some(t.clone()));
                    }
                }
            }
            // a tab dragged over the consoles: light up where it would go
            let target = |p: egui::Pos2| {
                cells.iter().find(|(_, c)| c.contains(p)).map(|(t, c)| {
                    let side =
                        split::side_at((p.x - c.left()) / c.width(), (p.y - c.top()) / c.height());
                    (t.clone(), *c, side)
                })
            };
            if let (Some(dt), Some(p)) = (self.drag_tab.clone(), ptr) {
                if let Some((at, c, side)) = target(p) {
                    if at != dt {
                        let m = c.center();
                        let half = match side {
                            split::Side::Left => {
                                egui::Rect::from_min_max(c.min, egui::pos2(m.x, c.max.y))
                            }
                            split::Side::Right => {
                                egui::Rect::from_min_max(egui::pos2(m.x, c.min.y), c.max)
                            }
                            split::Side::Top => {
                                egui::Rect::from_min_max(c.min, egui::pos2(c.max.x, m.y))
                            }
                            split::Side::Bottom => {
                                egui::Rect::from_min_max(egui::pos2(c.min.x, m.y), c.max)
                            }
                        };
                        let a = theme::accent();
                        ui.painter().rect(
                            half.shrink(4.0),
                            theme::radius(),
                            Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 40),
                            egui::Stroke::new(2.0, a),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }
            if let (Some(dt), Some(p)) = (dropped, ptr) {
                if let Some((at, _, side)) = target(p) {
                    let mut l = layout.clone();
                    if at != dt {
                        if split::insert(&mut l, &at, &dt, side) {
                            self.splits.insert(sid.clone(), l);
                            self.tabs.insert(sid.clone(), Some(dt.clone()));
                            if let Some(s) = self.sessions.get_mut(&dt) {
                                s.want_focus = true;
                            }
                        } else {
                            self.note(format!("A split shows up to {} consoles", split::MAX), true);
                        }
                    }
                }
            }
            return;
        }

        // how to see the panes: the cards (as always) or a board by state
        if !space.panes.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("View").small().color(theme::muted()));
                let before = self.panes_view;
                crate::kit::segmented_small(
                    ui,
                    &mut self.panes_view,
                    &[
                        (PanesView::Cards, "Cards"),
                        (PanesView::Board, "Board"),
                        (PanesView::Git, "Git"),
                    ],
                );
                if before != self.panes_view {
                    self.save_ui_state();
                }
            });
            ui.add_space(4.0);
        }
        if self.panes_view == PanesView::Board && !space.panes.is_empty() {
            self.space_board(ui, &space, color);
            return;
        }
        if self.panes_view == PanesView::Git && !space.panes.is_empty() {
            let cfg = self.cfg.clone();
            if let Some(e) = self.git.show(ui, &space, &cfg) {
                self.edit(|c| match e {
                    git_ui::GitEdit::SetSpace(sid, id) => {
                        if let Some(s) = c.spaces.iter_mut().find(|s| s.id == sid) {
                            s.git_identity = id;
                        }
                    }
                    git_ui::GitEdit::Save(name, id) => {
                        c.git_logins.insert(name, id);
                    }
                    git_ui::GitEdit::Remove(name) => {
                        c.git_logins.remove(&name);
                    }
                });
            }
            if self.git.take_tab_changed() {
                self.save_ui_state();
            }
            return;
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // cards can be dragged by their grip; the others slide to make room
                let gap = 8.0;
                let grip_w = 0.0;
                let dragging = self
                    .drag_pane
                    .clone()
                    .filter(|t| t.split_once('/').is_some_and(|(s, _)| s == sid));
                let (ptr, down) =
                    ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
                let heights: std::collections::HashMap<String, f32> = self.card_h.clone();
                let h_of = |p: &Pane| *heights.get(&format!("{sid}/{}", p.id)).unwrap_or(&90.0);
                let others: Vec<&Pane> = space
                    .panes
                    .iter()
                    .filter(|p| dragging.as_deref() != Some(format!("{sid}/{}", p.id).as_str()))
                    .collect();
                let top = ui.cursor().top();
                let target = dragging.as_ref().map(|_| {
                    // where the dragged card's middle is now
                    let dh = dragging
                        .as_ref()
                        .and_then(|d| heights.get(d).copied())
                        .unwrap_or(90.0);
                    let y = ptr.map(|p| p.y - self.drag_off + dh / 2.0).unwrap_or(top);
                    let mut acc = top;
                    let mut t = 0;
                    for p in &others {
                        let h = h_of(p);
                        if y > acc + h / 2.0 {
                            t += 1;
                        }
                        acc += h + gap;
                    }
                    t
                });
                let mut slots: Vec<Option<&Pane>> = others.iter().map(|p| Some(*p)).collect();
                if let Some(t) = target {
                    slots.insert(t, None);
                }
                if dragging.is_none() {
                    slots = space.panes.iter().map(Some).collect();
                }
                let mut float: Option<(egui::Rect, String)> = None;
                let mut drag_start: Option<String> = None;
                for slot in slots {
                    let w = ui.available_width();
                    let Some(pane) = slot else {
                        let id = dragging.clone().unwrap_or_default();
                        let h = *heights.get(&id).unwrap_or(&90.0);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                        ui.interact(rect, egui::Id::unique(("pane-grip", &id)), Sense::drag());
                        chrome::dotted_rect(
                            ui.painter(),
                            rect.shrink(1.0),
                            theme::radius(),
                            theme::accent(),
                        );
                        float = Some((rect, id));
                        ui.add_space(gap);
                        continue;
                    };
                    let key = format!("{sid}/{}", pane.id);
                    let h = h_of(pane);
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                    // cards slide to a new place when they move (measured from the list's
                    // top: scrolling moves them all at once, no wave)
                    let origin = ui.min_rect().top();
                    let y = origin
                        + ui.ctx().animate_value_with_time(
                            egui::Id::unique(("pane-y", &key)),
                            rect.top() - origin,
                            0.14,
                        );
                    // drag from the card, but not from its buttons on the right
                    let grip = egui::Rect::from_min_size(
                        egui::pos2(rect.left(), y),
                        Vec2::new((w - 150.0).max(40.0), h),
                    );
                    let g = ui.interact(grip, egui::Id::unique(("pane-grip", &key)), Sense::drag());
                    if g.dragged() && self.drag_pane.is_none() && drag_start.is_none() {
                        if let Some((o, now)) =
                            ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()))
                        {
                            if (now - o).length() > 8.0 {
                                drag_start = Some(key.clone());
                                self.drag_off = o.y - y;
                            }
                        }
                    }
                    let card_rect = egui::Rect::from_min_size(
                        egui::pos2(rect.left() + grip_w, y),
                        Vec2::new(w - grip_w, 10_000.0),
                    );
                    let used = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                            self.pane_card(ui, &space, pane, color);
                        })
                        .response
                        .rect
                        .height();
                    if (used - h).abs() > 0.5 {
                        self.card_h.insert(key.clone(), used);
                        ui.ctx().request_repaint();
                    }
                    if g.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    ui.add_space(gap);
                }
                if let Some(id) = drag_start {
                    self.drag_pane = Some(id);
                }
                if let (Some((slot, id)), Some(p)) = (float, ptr) {
                    let name = id
                        .split_once('/')
                        .and_then(|(_, pn)| space.pane(pn))
                        .map(|pn| pn.display_name().to_string())
                        .unwrap_or_default();
                    let r = egui::Rect::from_min_size(
                        egui::pos2(slot.left(), p.y - self.drag_off),
                        Vec2::new(slot.width(), slot.height().min(90.0)),
                    );
                    let painter = ui.ctx().layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::unique("pane-drag"),
                    ));
                    painter.add(
                        egui::Shadow {
                            offset: [0, 6],
                            blur: 18,
                            spread: 0,
                            color: Color32::from_black_alpha(120),
                        }
                        .as_shape(r, theme::radius()),
                    );
                    painter.rect_filled(r, theme::radius(), theme::card());
                    painter.rect_stroke(
                        r,
                        theme::radius(),
                        egui::Stroke::new(1.0, theme::accent()),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        egui::pos2(r.left() + 18.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        name,
                        egui::FontId::proportional(crate::theme::fs(15.0)),
                        theme::text(),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if let (Some(id), Some(t)) = (dragging, target) {
                    if !down {
                        self.drag_pane = None;
                        if let Some((sp, pn)) = id.split_once('/') {
                            self.move_pane_to(sp, pn, t);
                        }
                    }
                } else if self.drag_pane.is_some() && !down {
                    self.drag_pane = None;
                }
                if space.panes.is_empty() {
                    if let Some(choice) = empty_space(ui, space.display_name()) {
                        let draft = match choice {
                            Some(kind) => editor::PaneDraft::preset(&space, kind),
                            None => editor::PaneDraft::new_pane(&space),
                        };
                        self.editor = Some(editor::Editor::Pane(Box::new(draft)));
                    }
                }
            });
    }

    fn pane_card(&mut self, ui: &mut egui::Ui, space: &Space, pane: &Pane, space_color: Color32) {
        let target = format!("{}/{}", space.id, pane.id);
        // a browser pane without a name of its own: its page's title
        let card_name = match (&pane.name, self.web.tabs.get(&target)) {
            (None, Some(w)) => w.label(),
            _ => pane.display_name().to_string(),
        };
        let color = theme::hex(pane.color.as_deref()).unwrap_or(space_color);
        let state = self.state_of(&target);
        let what = match (&pane.agent, &pane.command) {
            _ if pane.kind == PaneKind::Web => {
                // where its tab is now, else where it opens
                self.web
                    .tabs
                    .get(&target)
                    .map(|w| w.url.clone())
                    .or_else(|| pane.url.clone())
                    .unwrap_or_default()
            }
            _ if pane.forward.is_some() => {
                let f = pane.forward.as_ref().unwrap();
                format!("forward localhost:{} → {} {}", f.local, f.ssh, f.remote)
            }
            (Some(a), _) => {
                let mut s = match a.kind {
                    AgentKind::Claude => "Claude Code",
                    AgentKind::Codex => "Codex",
                    AgentKind::OllamaClaude => "Claude Code on Ollama",
                    AgentKind::Custom => "custom agent",
                }
                .to_string();
                if let Some(m) = &a.model {
                    s += &format!(" · {m}");
                }
                if let Some(r) = &a.resume {
                    s += &format!(" · resume {}", short(r));
                }
                s
            }
            (None, Some(c)) => c.join(" "),
            _ if pane.remote.is_some() => "shell".to_string(),
            _ => format!("shell ({})", self.cfg.settings.default_shell),
        };
        // where it runs, when not on this PC: "shell · ssh box"
        let what = match &pane.remote {
            Some(r) => format!("{what} · {}", r.label()),
            None => what,
        };
        let mut facts = Vec::new();
        if !pane.startup.depends_on.is_empty() {
            facts.push(format!("after {}", pane.startup.depends_on.join(", ")));
        }
        if pane.startup.restart != Restart::Never {
            facts.push(match pane.startup.restart {
                Restart::OnFailure => "restart on failure".to_string(),
                _ => "restart always".to_string(),
            });
        }
        if let Some(r) = &pane.startup.ready {
            if let Some(p) = r.port {
                facts.push(format!("ready :{p}"));
            } else if let Some(u) = &r.url {
                facts.push(format!("ready {u}"));
            }
        }
        if let Some(p) = &pane.profile {
            facts.push(format!("profile {p}"));
        }
        // the repo it works in: its name, branch and what is not committed yet
        let repo_line = self.repos.get(&space.id).and_then(|r| {
            let list: Vec<agentdeck_core::repos::Repo> =
                r.repos.iter().map(|(x, _)| x.clone()).collect();
            let i = agentdeck_core::repos::repo_of_pane(&list, space, pane)?;
            let (repo, st) = &r.repos[i];
            st.clone().map(|st| (repo.name.clone(), st))
        });

        let mut act: Option<CardAct> = None;
        let has_tab = self.sessions.contains_key(&target);
        let running_info = self.running.get(&target).map(|l| {
            format!(
                "supervisor pid {} · programs {:?}",
                l.supervisor_pid, l.child_pids
            )
        });
        let reconnecting = self.link_down.contains(&target);
        let (dot, tip) = match state {
            Some(State::Running) if reconnecting => (
                theme::waiting(),
                "reconnecting: the connection dropped and AgentDeck is getting it back",
            ),
            Some(State::Running) => (theme::running(), "running"),
            Some(State::Waiting) => (
                theme::waiting(),
                "waiting (delay, dependencies, restart) or showing an error",
            ),
            None => (theme::stopped(), "stopped"),
        };
        // a double click on the card shows its console. The click area is made before the
        // card's buttons so they stay on top (it uses the card's size from the last frame)
        let card_id = ui.make_persistent_id(("pane-card", &target));
        let card_hit = ui
            .data(|d| d.get_temp::<egui::Rect>(card_id))
            .map(|r| ui.interact(r, card_id.with("hit"), Sense::click()));
        let hot = card_hit.as_ref().is_some_and(|r| r.contains_pointer());
        let strength = glass::hover(ui, card_id, hot);
        let surface = pane_surface(ui, hot);
        let card = surface
            .fill(surface.fill.blend(glass::wash(color, strength)))
            .inner_margin(egui::Margin::symmetric(theme::m(20.0), theme::m(16.0)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // buttons on the title row; only very narrow cards put them on their own row
                let wide = ui.available_width() > 380.0;
                let title = |ui: &mut egui::Ui| {
                    // one line for all: text of two sizes shares its bottom (near enough its
                    // baseline), and the square and the dot sit on the letters' middle, which is
                    // a little under the middle of their line
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Max), |ui| {
                        let line_h = |ui: &egui::Ui, f: egui::FontId| {
                            ui.painter()
                                .layout_no_wrap("Hg".into(), f, theme::text())
                                .size()
                                .y
                        };
                        let big = crate::theme::fs(15.0);
                        let small = ui
                            .style()
                            .text_styles
                            .get(&egui::TextStyle::Small)
                            .map_or(11.0, |f| f.size);
                        let h = line_h(ui, egui::FontId::proportional(big));
                        let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, h), Sense::hover());
                        ui.painter().rect_filled(
                            egui::Rect::from_center_size(
                                r.center() + Vec2::new(0.0, big * 0.12),
                                Vec2::splat(10.0),
                            ),
                            3.0,
                            color,
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&card_name)
                                    .strong()
                                    .size(crate::theme::fs(15.0)),
                            )
                            .truncate(),
                        );
                        // what doesn't fit next to the buttons is left out, not drawn under them
                        fit_label(
                            ui,
                            RichText::new(match pane.kind {
                                PaneKind::Web => "browser".to_string(),
                                k => format!("{k:?}").to_lowercase(),
                            })
                            .small()
                            .color(theme::muted()),
                        );
                        if state.is_some() && ui.available_width() > 12.0 {
                            let sh = line_h(ui, egui::FontId::proportional(small));
                            let (r, resp) =
                                ui.allocate_exact_size(Vec2::new(12.0, sh), Sense::hover());
                            ui.painter().circle_filled(
                                r.center() + Vec2::new(0.0, small * 0.12),
                                3.5,
                                dot,
                            );
                            resp.on_hover_text(tip);
                            fit_label(
                                ui,
                                RichText::new(tip.split([' ', ':']).next().unwrap_or(tip))
                                    .small()
                                    .color(dot),
                            );
                        }
                    });
                };
                if wide {
                    // the buttons first: the title gets the room that is left, never more
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            card_controls(
                                ui,
                                state.is_some(),
                                pane.startup.autostart,
                                has_tab,
                                pane.remote.is_none() && pane.kind != PaneKind::Web,
                                pane.kind == PaneKind::Web,
                                &mut act,
                            );
                            ui.add_space(8.0);
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let room = ui.max_rect().intersect(ui.clip_rect());
                                    ui.set_clip_rect(room);
                                    title(ui);
                                },
                            );
                        });
                    });
                } else {
                    ui.horizontal(title);
                }
                ui.label(RichText::new(what).monospace().color(theme::text_dim()));
                if let Some((name, st)) = &repo_line {
                    repos_ui::pane_line(ui, name, st);
                }
                if !facts.is_empty() {
                    ui.label(
                        RichText::new(facts.join("  ·  "))
                            .small()
                            .color(theme::muted()),
                    );
                }
                if let Some(info) = &running_info {
                    ui.label(RichText::new(info).small().color(theme::muted()));
                }
                if !wide {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            card_controls(
                                ui,
                                state.is_some(),
                                pane.startup.autostart,
                                has_tab,
                                pane.remote.is_none() && pane.kind != PaneKind::Web,
                                pane.kind == PaneKind::Web,
                                &mut act,
                            );
                        });
                    });
                }
            });
        pane_reflection(ui.painter(), card.response.rect, strength);
        ui.data_mut(|d| d.insert_temp(card_id, card.response.rect));
        if has_tab && act.is_none() && card_hit.is_some_and(|r| r.double_clicked()) {
            act = Some(CardAct::Open);
        }
        let (sid, pid) = (space.id.clone(), pane.id.clone());
        match act {
            Some(CardAct::Start) => self.start(&target, false),
            Some(CardAct::Stop) => self.stop(&target),
            Some(CardAct::Autostart(on)) => self.edit(|c| {
                if let Some(x) = c
                    .space_mut(&sid)
                    .and_then(|s| s.panes.iter_mut().find(|x| x.id == pid))
                {
                    x.startup.autostart = on;
                }
            }),
            Some(CardAct::Duplicate) => self.duplicate_pane(&space.id, &pane.id),
            Some(CardAct::Delete) => {
                self.delete_pane = Some((space.id.clone(), pane.id.clone()));
            }
            Some(CardAct::Open) => {
                self.tabs.insert(space.id.clone(), Some(target.clone()));
            }
            Some(CardAct::Folder) => self.open_pane_folder(&space.id, &pane.id),
            Some(CardAct::TempTerminal) => self.open_temp_console(&space.id, &pane.id),
            Some(CardAct::Edit) => {
                self.editor = Some(editor::Editor::Pane(Box::new(editor::PaneDraft::edit(
                    space, pane,
                ))))
            }
            None => {}
        }
    }
}

impl App {
    /// A key for the current update state worth telling about (None when there is nothing).
    fn update_key(&self) -> Option<String> {
        use updater::State as U;
        match self.updater.state() {
            U::Idle | U::UpToDate | U::Checking => None,
            U::Available(av) => Some(format!("available {}", av.version)),
            U::Installing(..) => Some("installing".into()),
            U::Ready(v) => Some(format!("ready {v}")),
            U::Failed(e) => Some(format!("failed {e}")),
        }
    }

    fn update_pending(&self) -> bool {
        self.update_key().is_some()
    }

    /// Footer text next to the gear: the version, or "Update" to bring the card back.
    fn update_status(&mut self, ui: &mut egui::Ui) {
        use updater::State as U;
        if matches!(self.updater.state(), U::Checking) {
            ui.label(RichText::new("checking…").small().color(theme::muted()));
            return;
        }
        let key = self.update_key();
        if key.is_some() && self.update_dismissed == key {
            let r = ui
                .add(
                    egui::Label::new(RichText::new("Update").small().color(theme::accent()))
                        .sense(Sense::click()),
                )
                .on_hover_text("Show the update");
            if r.clicked() {
                self.update_dismissed = None;
            }
        } else {
            let r = ui
                .add(
                    egui::Label::new(
                        RichText::new(format!("v{}", agentdeck_core::update::CURRENT))
                            .small()
                            .color(theme::muted()),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("What's new, and updates");
            if r.clicked() {
                self.whats_new.open = true;
            }
        }
    }

    /// Floating card over the footer while an update is available / installing / ready.
    /// A click anywhere else hides it (the footer then shows "Update" to bring it back).
    fn update_popover(&mut self, ctx: &egui::Context, anchor: egui::Pos2) {
        use updater::State as U;
        let Some(key) = self.update_key() else {
            self.update_dismissed = None;
            return;
        };
        if self.update_dismissed.as_ref() == Some(&key) {
            return;
        }
        let state = self.updater.state();
        let inside = self.sessions.values().filter(|s| !s.exited()).count();
        let mut action: Option<UpdateAct> = None;
        let area = egui::Area::new(egui::Id::unique("update-popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::card())
                    .corner_radius(theme::radius())
                    .inner_margin(egui::Margin::same(theme::m(16.0)))
                    .show(ui, |ui| {
                        ui.set_width(220.0);
                        match &state {
                            U::Available(av) => {
                                ui.label(RichText::new("Update available").strong());
                                ui.label(
                                    RichText::new(format!(
                                        "Version {} is ready to install. You have {}.",
                                        av.version,
                                        agentdeck_core::update::CURRENT
                                    ))
                                    .small()
                                    .color(theme::muted()),
                                );
                                ui.add_space(6.0);
                                if crate::glass::action(
ui,
egui::Button::new(
                                            RichText::new(format!("Install v{}", av.version)).strong(),
                                        ).fill(theme::darken(theme::accent())),
Some(crate::theme::accent()),
)
                                    .on_hover_text(format!("Release notes: {}", av.page))
                                    .clicked()
                                {
                                    action = Some(UpdateAct::Install);
                                }
                                if crate::kit::small_button(ui, "What's new").clicked() {
                                    action = Some(UpdateAct::WhatsNew);
                                }
                            }
                            U::Installing(done, total) => {
                                ui.label(RichText::new("Updating").strong());
                                let pct = if *total > 0 {
                                    *done as f32 / *total as f32
                                } else {
                                    0.0
                                };
                                ui.add(egui::ProgressBar::new(pct).show_percentage());
                            }
                            U::Ready(v) => {
                                ui.label(RichText::new(format!("Version {v} installed")).strong());
                                ui.label(
                                    RichText::new(if inside > 0 {
                                        format!(
                                            "Restart to use it. {inside} terminal(s) in the window will end."
                                        )
                                    } else {
                                        "Restart to use it.".to_string()
                                    })
                                    .small()
                                    .color(theme::muted()),
                                );
                                ui.add_space(6.0);
                                if crate::glass::action(
                                    ui,
                                    egui::Button::new(RichText::new("Restart to update").strong()).fill(theme::darken(theme::running())),
                                    Some(crate::theme::running()),
                                )
                                    .clicked()
                                {
                                    action = Some(UpdateAct::Restart);
                                }
                            }
                            U::Failed(e) => {
                                ui.label(RichText::new("Update failed").strong().color(theme::failed()));
                                ui.label(RichText::new(e).small().color(theme::muted()));
                                ui.add_space(6.0);
                                if crate::glass::action(ui, egui::Button::new("Retry"), None).clicked() {
                                    action = Some(UpdateAct::Retry);
                                }
                            }
                            _ => {}
                        }
                    });
            });
        // a press anywhere outside the card hides it
        let rect = area.response.rect;
        let outside = area.response.clicked_elsewhere()
            || ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))
            });
        match action {
            Some(UpdateAct::Install) => self.updater.install(ctx),
            Some(UpdateAct::Restart) => {
                if self.sessions.values().any(|s| s.is_hosted() && !s.exited()) {
                    self.restart_dialog = true;
                } else {
                    self.allow_close = true;
                    updater::restart(ctx);
                }
            }
            Some(UpdateAct::Retry) => self.updater.check(ctx, false),
            Some(UpdateAct::WhatsNew) => self.whats_new.open = true,
            None => {
                if outside {
                    self.update_dismissed = Some(key);
                }
            }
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

/// A task's right-click menu.
fn task_menu(ui: &mut egui::Ui) -> Option<TaskAct> {
    let mut a = None;
    if ui.button("Open in editor").clicked() {
        a = Some(TaskAct::Code);
    }
    if ui.button("Merge into its branch…").clicked() {
        a = Some(TaskAct::Merge);
    }
    if ui.button("Push and open a PR…").clicked() {
        a = Some(TaskAct::Pr);
    }
    ui.separator();
    if ui.button("New console in this task").clicked() {
        a = Some(TaskAct::Console);
    }
    if ui
        .button(RichText::new("Discard task…").color(theme::failed()))
        .clicked()
    {
        a = Some(TaskAct::Discard);
    }
    a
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
    theme::m(12.0).max(6)
}

/// Over a console that is closing (its program was asked to stop): greyed out, a spinner
/// and "Closing…" in the middle, and clicks no longer reach it.
fn closing_veil(ui: &mut egui::Ui, area: egui::Rect) {
    let _ = ui.interact(
        area,
        ui.scope_id().with("closing"),
        egui::Sense::click_and_drag(),
    );
    let p = ui.painter_at(area);
    p.rect_filled(area, 0.0, theme::chrome().gamma_multiply(0.75));
    let c = area.center();
    let text = p.layout_no_wrap(
        "Closing…".to_string(),
        egui::FontId::proportional(16.0),
        theme::text(),
    );
    let w = 22.0 + 10.0 + text.size().x;
    let left = c.x - w / 2.0;
    ui.put(
        egui::Rect::from_center_size(egui::pos2(left + 11.0, c.y), egui::vec2(22.0, 22.0)),
        egui::Spinner::new().size(22.0).color(theme::text()),
    );
    p.galley(
        egui::pos2(left + 32.0, c.y - text.size().y / 2.0),
        text,
        theme::text(),
    );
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

/// The values the meter can show for a tab, in the order a click goes through them.
fn meter_items(u: &usage::Summary, context: bool, plan: bool) -> Vec<MeterItem> {
    let now = usage::now_secs();
    let mut v = Vec::new();
    if plan {
        for l in u.plan.iter().filter(|l| !l.stale(now)) {
            let (short, name) = match l.span.as_str() {
                "5h" => ("5h", "5-hour window"),
                "week" => ("Week", "Week"),
                _ => continue,
            };
            v.push(MeterItem {
                key: l.span.clone(),
                short,
                name,
                share: (l.used / 100.0).clamp(0.0, 1.0),
                detail: l
                    .resets
                    .map(|r| format!("resets in {}", usage::until(r, now)))
                    .unwrap_or_default(),
            });
        }
    }
    if context && u.window > 0 {
        v.push(MeterItem {
            key: "context".into(),
            short: "Context",
            name: "Context",
            share: (u.context as f32 / u.window as f32).clamp(0.0, 1.0),
            detail: format!(
                "{} of {} tokens in the model's mind",
                usage::tokens(u.context),
                usage::tokens(u.window)
            ),
        });
    }
    v
}

/// What the cost chip can show, in the order a click goes through them: ("session" |
/// "today", its text). A local model is free: one value only.
fn cost_items(
    u: &usage::Summary,
    dollars: bool,
    today_total: f64,
    today_tokens: u64,
) -> Vec<(&'static str, String)> {
    match u.cost {
        _ if u.local => vec![("session", "local model · free".into())],
        Some(c) if dollars => vec![
            ("session", format!("{} this session", usage::dollars(c))),
            ("today", format!("{} today", usage::dollars(today_total))),
        ],
        _ => vec![
            (
                "session",
                format!("{} tokens this session", usage::tokens(u.tokens)),
            ),
            (
                "today",
                format!("{} tokens today", usage::tokens(today_tokens)),
            ),
        ],
    }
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

/// How wide the cost chip is: as wide as the longest text it rolls through.
fn cost_chip_width(ui: &egui::Ui, texts: &[&str]) -> f32 {
    let font = egui::FontId::proportional(theme::fs(12.5));
    let w = texts
        .iter()
        .map(|t| {
            ui.painter()
                .layout_no_wrap(t.to_string(), font.clone(), theme::text())
                .size()
                .x
        })
        .fold(0.0, f32::max);
    w + ui.spacing().button_padding.x * 2.0
}

/// The cost chip: its text on a card, rolling up to the next text like the agent meter.
/// `texts`: everything it can show (it is as wide as the widest, so it doesn't jump).
fn cost_chip(
    ui: &mut egui::Ui,
    text: &str,
    from: Option<(&str, f32)>,
    texts: &[&str],
) -> Option<egui::Response> {
    let font = egui::FontId::proportional(theme::fs(12.5));
    let w = cost_chip_width(ui, texts) - ui.spacing().button_padding.x * 2.0;
    let pad = ui.spacing().button_padding;
    let h = ui.spacing().interact_size.y;
    // no room for the whole chip: none of it (half a price reads wrong)
    if w + pad.x * 2.0 > ui.available_width() {
        return None;
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w + pad.x * 2.0, h), Sense::click());
    glass::control(ui, rect, &resp, 6.0, theme::card());
    let p = ui.painter_at(rect);
    let draw = |t: &str, dy: f32, alpha: f32| {
        p.text(
            rect.center() + Vec2::new(0.0, dy),
            egui::Align2::CENTER_CENTER,
            t,
            font.clone(),
            theme::text().gamma_multiply(alpha),
        );
    };
    match from {
        Some((old, t)) => {
            let e = 1.0 - (1.0 - t).powi(3);
            draw(old, -e * h, 1.0 - e);
            draw(text, (1.0 - e) * h, e);
        }
        None => draw(text, 0.0, 1.0),
    }
    Some(resp.on_hover_cursor(egui::CursorIcon::PointingHand))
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

/// What hovering the cost chip shows (like the CPU history): every agent console with its
/// model, tokens and cost, and today's total.
fn spending_card(ui: &mut egui::Ui, rows: &[SpendRow], today: &str, dollars: bool) {
    let muted = |s: &str| RichText::new(s).small().color(theme::muted());
    ui.label(muted(if dollars {
        "Spending (estimated from list prices)"
    } else {
        "Spending"
    }));
    ui.add_space(4.0);
    if rows.is_empty() {
        ui.label(muted("No agent sessions yet."));
    }
    egui::Grid::new("spending")
        .num_columns(5)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for r in rows {
                let (g, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                chrome::paint_glyph(ui.painter(), g.center(), 13.0, r.glyph);
                ui.label(RichText::new(&r.name).color(theme::text()));
                ui.label(muted(&r.model));
                ui.label(muted(&r.tokens));
                ui.label(if r.free {
                    RichText::new(&r.cost).color(theme::running())
                } else {
                    RichText::new(&r.cost).color(theme::text())
                });
                ui.end_row();
            }
        });
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(muted("Today, these sessions"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(today).strong().color(theme::text()));
        });
    });
    if dollars {
        ui.label(muted(
            "On a subscription there is nothing to pay per token: dollars\nshow what the same work would cost on the API.",
        ));
    }
}

/// What hovering the agent meter shows (like the CPU history): the plan's 5-hour window,
/// its week and the context, as bars, with when each limit starts over.
fn meter_card(ui: &mut egui::Ui, items: &[MeterItem], price: &[(&str, String)]) {
    let muted = |s: String| RichText::new(s).small().color(theme::muted());
    ui.label(muted("Plan and context".into()));
    let now_used = |it: &MeterItem| {
        // "used": Codex's own /status shows what is left, which reads like the opposite
        RichText::new(format!("{}  {:.0}% used", it.name, it.share * 100.0))
            .color(meter_color(it.share))
    };
    for it in items {
        ui.add_space(4.0);
        ui.label(now_used(it));
        let (bar, _) = ui.allocate_exact_size(Vec2::new(220.0, 6.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, 3.0, theme::card());
        let mut fill = bar;
        fill.set_width(bar.width() * it.share);
        p.rect_filled(fill, 3.0, meter_color(it.share));
        if !it.detail.is_empty() {
            ui.label(muted(it.detail.clone()));
        }
    }
    if !items.iter().any(|i| i.key != "context") {
        ui.add_space(4.0);
        ui.label(muted(
            "No plan numbers yet: Claude sends them after its first\nreply (Pro and Max plans), Codex too. Still none after\na reply? The tab may have started before AgentDeck\nasked for them (v0.1.45): Restart it, it goes on with\nthe same conversation."
                .into(),
        ));
    }
    if !price.is_empty() {
        ui.separator();
        for (k, v) in price {
            ui.horizontal(|ui| {
                ui.label(muted((*k).into()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(v).color(theme::text()));
                });
            });
        }
    }
    ui.add_space(4.0);
    ui.label(muted("Click to show the next one".into()));
    // keep the countdown moving
    ui.ctx().request_repaint_after(Duration::from_secs(30));
}

/// Blue, amber past 60 %, red past 85 %.
fn meter_color(share: f32) -> egui::Color32 {
    if share > 0.85 {
        theme::failed()
    } else if share > 0.6 {
        theme::waiting()
    } else {
        theme::accent()
    }
}

/// The agent meter: a name, a bar and a percentage. `from`: the value it is rolling away
/// from and how far along (0..1); the old one goes up and out, the new one comes up from
/// below.
fn meter_widget(
    ui: &mut egui::Ui,
    item: &MeterItem,
    from: Option<(&MeterItem, f32)>,
) -> egui::Response {
    let font = egui::FontId::proportional(theme::fs(12.5));
    let width = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_string(), font.clone(), theme::text())
            .size()
            .x
    };
    // as wide as its name (while rolling, the wider of the two): no gap before a short one
    let name_w = from
        .map_or(0.0, |(o, _)| width(o.short))
        .max(width(item.short));
    let pct_w = width("100%");
    let h = ui.spacing().interact_size.y;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(name_w + 6.0 + 64.0 + 6.0 + pct_w, h),
        Sense::click(),
    );
    let p = ui.painter_at(rect);
    let draw = |it: &MeterItem, dy: f32, alpha: f32| {
        let r = rect.translate(Vec2::new(0.0, dy));
        let c = r.center().y;
        // next to its bar whatever its length
        p.text(
            egui::pos2(r.left() + name_w, c),
            egui::Align2::RIGHT_CENTER,
            it.short,
            font.clone(),
            theme::muted().gamma_multiply(alpha),
        );
        let bar = egui::Rect::from_min_size(
            egui::pos2(r.left() + name_w + 6.0, c - 3.0),
            Vec2::new(64.0, 6.0),
        );
        p.rect_filled(bar, 3.0, theme::hover().gamma_multiply(alpha));
        let mut fill = bar;
        fill.set_width(bar.width() * it.share);
        p.rect_filled(fill, 3.0, meter_color(it.share).gamma_multiply(alpha));
        p.text(
            egui::pos2(bar.right() + 6.0, c),
            egui::Align2::LEFT_CENTER,
            format!("{:.0}%", it.share * 100.0),
            font.clone(),
            theme::text().gamma_multiply(alpha),
        );
    };
    match from {
        Some((old, t)) => {
            let e = 1.0 - (1.0 - t).powi(3);
            draw(old, -e * h, 1.0 - e);
            draw(item, (1.0 - e) * h, e);
        }
        None => draw(item, 0.0, 1.0),
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "5h 35% · week 79%" (limits whose window ended are left out).
fn plan_text(plan: &[usage::Limit]) -> String {
    let now = usage::now_secs();
    plan.iter()
        .filter(|l| !l.stale(now))
        .map(|l| format!("{} {:.0}%", l.span, l.used))
        .collect::<Vec<_>>()
        .join(" · ")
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

/// One card of the board.
#[allow(clippy::too_many_arguments)]
fn board_card(
    ui: &mut egui::Ui,
    name: &str,
    space: &str,
    what: &str,
    what_color: Color32,
    color: Color32,
    dim: bool,
    hint: &str,
    repo: Option<&(String, agentdeck_core::repos::RepoStatus)>,
) -> egui::Response {
    let room = theme::room();
    let (name_f, what_f) = (theme::fs(14.0), theme::fs(12.0));
    let pad = 10.0 * room;
    // two more lines when the pane's repo is known
    let card_h = name_f
        + what_f
        + 10.0
        + 2.0 * pad
        + if repo.is_some() {
            2.0 * (what_f + 3.0)
        } else {
            0.0
        };
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width() - 8.0, card_h),
        Sense::click(),
    );
    // text never runs past the card
    let p = ui.painter().with_clip_rect(rect);
    glass::control(ui, rect, &resp, theme::radius().min(10.0), theme::card());
    // the pane's color down the left edge
    p.rect_filled(
        egui::Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())),
        theme::radius().min(10.0),
        color,
    );
    let inner = rect.shrink2(Vec2::new(pad + 4.0, pad));
    // the name gets what the space's name leaves, and is cut with "…" when longer
    let space_w = if space.is_empty() {
        0.0
    } else {
        p.layout_no_wrap(
            space.to_string(),
            egui::FontId::proportional(what_f),
            theme::muted(),
        )
        .size()
        .x + 10.0
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_string(),
        egui::FontId::proportional(name_f),
        if dim { theme::muted() } else { theme::text() },
    );
    job.wrap.max_width = (inner.width() - 4.0 - space_w).max(20.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let galley = p.layout_job(job);
    p.galley(
        egui::pos2(inner.left() + 4.0, inner.top()),
        galley,
        theme::text(),
    );
    if !space.is_empty() {
        p.text(
            egui::pos2(inner.right(), inner.top() + 1.0),
            egui::Align2::RIGHT_TOP,
            space,
            egui::FontId::proportional(what_f),
            theme::muted(),
        );
    }
    match repo {
        Some((rname, st)) => {
            p.text(
                egui::pos2(inner.left() + 4.0, inner.top() + name_f + 6.0),
                egui::Align2::LEFT_TOP,
                what,
                egui::FontId::proportional(what_f),
                what_color,
            );
            repos_ui::paint_two_lines(
                &p,
                egui::pos2(inner.left() + 4.0, inner.bottom()),
                what_f,
                rname,
                st,
            );
        }
        None => {
            p.text(
                egui::pos2(inner.left() + 4.0, inner.bottom()),
                egui::Align2::LEFT_BOTTOM,
                what,
                egui::FontId::proportional(what_f),
                what_color,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
}

/// The board's columns: needs you, working, done (quiet and ended), and, when there are any, the
/// panes that are not running. Returns what was clicked.
fn board_columns(
    ui: &mut egui::Ui,
    items: &[&InboxItem],
    stopped: &[StoppedPane],
    repos: &RepoLines,
) -> Option<BoardPick> {
    let mut picked = None;
    let mut heads = vec![
        ("Needs you", theme::waiting()),
        ("Working", theme::running()),
        ("Done", theme::muted()),
    ];
    if !stopped.is_empty() {
        heads.push(("Not running", theme::stopped()));
    }
    let column = |g: Inbox| match g {
        Inbox::NeedsYou => 0,
        Inbox::Working => 1,
        Inbox::Quiet | Inbox::Ended => 2,
    };
    let room = theme::room();
    ui.columns(heads.len(), |cols| {
        for (i, ui) in cols.iter_mut().enumerate() {
            let (title, color) = heads[i];
            let mine: Vec<&&InboxItem> = items.iter().filter(|it| column(it.group) == i).collect();
            let count = if i == 3 { stopped.len() } else { mine.len() };
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().color(color));
                crate::kit::status_pill(ui, &count.to_string(), color);
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt(("board-column", i))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0 * room;
                    if count == 0 {
                        ui.label(RichText::new("Nothing here").small().color(theme::muted()));
                    }
                    if i == 3 {
                        for s in stopped {
                            let r = board_card(
                                ui,
                                &s.name,
                                "",
                                &s.what,
                                theme::muted(),
                                s.color,
                                true,
                                "Click to start it",
                                repos.get(&s.target),
                            );
                            if r.clicked() {
                                picked = Some(BoardPick::Start(s.target.clone()));
                            }
                        }
                        return;
                    }
                    for it in mine {
                        let what_color = if it.group == Inbox::NeedsYou {
                            theme::waiting()
                        } else if it.what.contains("error") {
                            theme::failed()
                        } else {
                            theme::muted()
                        };
                        let r = board_card(
                            ui,
                            &it.name,
                            &it.space,
                            &it.what,
                            what_color,
                            it.color,
                            false,
                            "Click to go to it",
                            repos.get(&it.target),
                        );
                        if r.clicked() {
                            picked = Some(BoardPick::Open(it.target.clone()));
                        }
                    }
                });
        }
    });
    picked
}

/// The "Ask several agents" dialog: the prompt, and the agent consoles that can get it.
struct AskDraft {
    prompt: String,
    /// (target "space/pane", label, on)
    rows: Vec<(String, String, bool)>,
    focus: bool,
}

/// A menu entry with an icon at its left: the whole row is the button.
fn menu_item(ui: &mut egui::Ui, glyph: chrome::Glyph, label: &str) -> egui::Response {
    let h = 28.0;
    // a fixed width: a menu is offered much more room than its entries need
    let w = 210.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    // drawn by hand: its name for screen readers and UI automation
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MenuItem, true, label));
    crate::glass::icon(ui, rect, &resp, theme::radius().min(8.0));
    chrome::paint_glyph(
        ui.painter(),
        rect.left_center() + egui::vec2(14.0, 0.0),
        18.0,
        glyph,
    );
    ui.painter().text(
        rect.left_center() + egui::vec2(32.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(theme::fs(14.0)),
        theme::text(),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The "other account's repo" note of each space, and when it was found.
type RepoNotes =
    std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (Instant, Option<String>)>>>;

/// An account label and the repo-owner note, when a space or pane has either.
type AccountNote = Option<(agentdeck_core::accounts::Label, Option<String>)>;

/// The account a space or pane runs as: a small tag, "work · me@example.com".
fn account_chip(ui: &mut egui::Ui, l: &agentdeck_core::accounts::Label) {
    let text = match &l.login {
        Some(e) => format!("{} · {e}", l.profile),
        None => l.profile.clone(),
    };
    egui::Frame::new()
        .fill(theme::hover())
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).small().color(theme::muted())).truncate());
        })
        .response
        .on_hover_text("The account its agents log in as");
}

/// The inbox card: every console by state. Returns the one clicked.
fn inbox_card(
    ui: &mut egui::Ui,
    items: &[InboxItem],
    recent: &[(String, String, String)],
) -> Option<String> {
    let room = theme::room();
    ui.set_width(380.0 * room.max(0.85));
    let mut picked = None;
    if items.is_empty() && recent.is_empty() {
        ui.label(RichText::new("No consoles open.").color(theme::muted()));
        return None;
    }
    let (name_f, what_f) = (theme::fs(14.0), theme::fs(12.0));
    let pad = 8.0 * room;
    let row_h = name_f + what_f + 6.0 + 2.0 * pad;
    let mut last = None;
    // a thin scrollbar that floats over the rows (no dark track), only when there is more to see
    ui.spacing_mut().scroll = egui::style::ScrollStyle::floating();
    egui::ScrollArea::vertical()
        .max_height(520.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0 * room;
            for it in items {
                if last != Some(it.group) {
                    ui.add_space(if last.is_some() { 12.0 * room } else { 2.0 });
                    let (title, color) = match it.group {
                        Inbox::NeedsYou => ("Needs you", theme::waiting()),
                        Inbox::Working => ("Working", theme::running()),
                        Inbox::Quiet => ("Quiet", theme::muted()),
                        Inbox::Ended => ("Ended", theme::muted()),
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(pad);
                        ui.label(RichText::new(title).small().strong().color(color));
                    });
                    ui.add_space(2.0 * room);
                    last = Some(it.group);
                }
                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
                let p = ui.painter();
                crate::glass::icon(ui, rect, &resp, theme::radius().min(10.0));
                let inner = rect.shrink2(Vec2::new(pad + 2.0, pad));
                p.circle_filled(
                    egui::pos2(inner.left() + 5.0, inner.top() + name_f * 0.6),
                    5.0,
                    it.color,
                );
                let x = inner.left() + 22.0;
                p.text(
                    egui::pos2(x, inner.top()),
                    egui::Align2::LEFT_TOP,
                    &it.name,
                    egui::FontId::proportional(name_f),
                    theme::text(),
                );
                // the space, as a small tag at the right of the name's line
                if !it.space.is_empty() {
                    let g = p.layout_no_wrap(
                        it.space.clone(),
                        egui::FontId::proportional(what_f - 1.0),
                        theme::muted(),
                    );
                    let w = g.size().x.min(inner.width() * 0.4);
                    let tag = egui::Rect::from_min_size(
                        egui::pos2(inner.right() - w - 10.0, inner.top() - 1.0),
                        Vec2::new(w + 10.0, g.size().y + 4.0),
                    );
                    p.rect_filled(tag, 8.0, theme::hover());
                    p.with_clip_rect(tag.shrink2(Vec2::new(5.0, 0.0))).galley(
                        egui::pos2(tag.left() + 5.0, tag.top() + 2.0),
                        g,
                        theme::muted(),
                    );
                }
                let what_color = if it.group == Inbox::NeedsYou {
                    theme::waiting()
                } else {
                    theme::muted()
                };
                p.text(
                    egui::pos2(x, inner.bottom()),
                    egui::Align2::LEFT_BOTTOM,
                    &it.what,
                    egui::FontId::proportional(what_f),
                    what_color,
                );
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    picked = Some(it.target.clone());
                }
            }
            // what consoles wanted lately, newest first (one line each)
            if !recent.is_empty() {
                ui.add_space(12.0 * room);
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.label(
                        RichText::new("Recent")
                            .small()
                            .strong()
                            .color(theme::muted()),
                    );
                });
                ui.add_space(2.0 * room);
                let line_h = name_f + 2.0 * pad * 0.6;
                for (t, name, what) in recent {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), line_h),
                        Sense::click(),
                    );
                    let p = ui.painter();
                    crate::glass::icon(ui, rect, &resp, theme::radius().min(10.0));
                    let inner = rect.shrink2(Vec2::new(pad + 2.0, 0.0));
                    let g = p.layout_no_wrap(
                        name.clone(),
                        egui::FontId::proportional(what_f + 1.0),
                        theme::text(),
                    );
                    let name_w = g.size().x;
                    p.galley(
                        egui::pos2(inner.left(), inner.center().y - g.size().y / 2.0),
                        g,
                        theme::text(),
                    );
                    let clip = egui::Rect::from_min_max(
                        egui::pos2(inner.left() + name_w + 8.0, rect.top()),
                        rect.right_bottom(),
                    );
                    p.with_clip_rect(clip).text(
                        egui::pos2(inner.left() + name_w + 8.0, inner.center().y),
                        egui::Align2::LEFT_CENTER,
                        what,
                        egui::FontId::proportional(what_f),
                        theme::muted(),
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        picked = Some(t.clone());
                    }
                }
            }
        });
    picked
}

/// The keyboard shortcuts, for the card behind the keyboard button in the top bar.
/// What an empty space shows: a friendly start, with the usual kinds of pane one click away.
/// Returns what was chosen: `Some(Some(kind))` for a tile, `Some(None)` for "something else".
fn empty_space(ui: &mut egui::Ui, space: &str) -> Option<Option<editor::PanePreset>> {
    use editor::PanePreset;
    let mut choice = None;
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new("Let's add your first pane")
                .size(theme::fs(21.0))
                .strong()
                .color(theme::text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "A pane is one program running in {space}: a coding agent, a dev server or a plain terminal."
            ))
            .color(theme::muted()),
        );
        ui.add_space(18.0);
        let tiles: [(PanePreset, chrome::Glyph, &str, &str); 4] = [
            (PanePreset::Claude, chrome::Glyph::Claude, "Claude Code", "an AI coding agent"),
            (PanePreset::Codex, chrome::Glyph::Codex, "Codex", "OpenAI's coding agent"),
            (PanePreset::Shell, chrome::Glyph::Shell, "Shell", "a plain terminal"),
            (PanePreset::Server, chrome::Glyph::Server, "Dev server", "like npm run dev"),
        ];
        let (w, h, gap) = (176.0, 88.0, 10.0);
        let per_row = if ui.available_width() >= 4.0 * w + 3.0 * gap { 4 } else { 2 };
        for row in tiles.chunks(per_row) {
            let row_w = row.len() as f32 * w + (row.len() as f32 - 1.0) * gap;
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - row_w) / 2.0).max(0.0));
                ui.spacing_mut().item_spacing.x = gap;
                for (preset, glyph, title, hint) in row {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
                    let hot = resp.hovered();
                    let p = ui.painter();
                    if theme::pal().glass.enabled {
                        glass::control(ui,rect,&resp,10.,theme::card());
                    } else {
                    p.rect_filled(rect, 10.0, if hot { theme::hover() } else { theme::card() });
                    p.rect_stroke(
                        rect,
                        10.0,
                        egui::Stroke::new(
                            1.0,
                            if hot { theme::accent() } else { theme::muted().gamma_multiply(0.3) },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    }
                    chrome::paint_glyph(p, rect.left_top() + egui::vec2(24.0, 26.0), 22.0, *glyph);
                    p.text(
                        rect.left_top() + egui::vec2(46.0, 26.0),
                        egui::Align2::LEFT_CENTER,
                        title,
                        egui::FontId::proportional(theme::fs(15.0)),
                        theme::text(),
                    );
                    p.text(
                        rect.left_top() + egui::vec2(14.0, 58.0),
                        egui::Align2::LEFT_CENTER,
                        hint,
                        egui::FontId::proportional(theme::fs(12.0)),
                        theme::muted(),
                    );
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        choice = Some(Some(*preset));
                    }
                }
            });
            ui.add_space(gap);
        }
        ui.add_space(6.0);
        if ui.link("Something else…").clicked() {
            choice = Some(None);
        }
        ui.add_space(10.0);
        ui.label(
            RichText::new("You can also add panes from the command line: agentdeck pane add <space> <id> --command \"…\"")
                .small()
                .color(theme::muted()),
        );
    });
    choice
}

fn shortcuts_card(ui: &mut egui::Ui, hotkey: &str) {
    ui.set_width(330.0);
    ui.label(RichText::new("Keyboard shortcuts").strong());
    ui.add_space(6.0);
    let hk = if hotkey.trim().is_empty() {
        "(off in Settings)".to_string()
    } else {
        hotkey
            .split('+')
            .map(|p| {
                let p = p.trim();
                let mut c = p.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join("+")
    };
    let groups: [(&str, Vec<(String, &str)>); 3] = [
        (
            "Moving around",
            vec![
                (shortcuts::text("next_tab"), "next tab"),
                (shortcuts::text("prev_tab"), "previous tab"),
                (
                    format!(
                        "{} / {}",
                        shortcuts::text("move_tab_left"),
                        shortcuts::text("move_tab_right")
                    ),
                    "move the tab left / right",
                ),
                (
                    format!(
                        "{} / {}",
                        shortcuts::text("next_space"),
                        shortcuts::text("prev_space")
                    ),
                    "next / previous space",
                ),
                (
                    // "Ctrl+1" stands for the keys 1 to 9
                    shortcuts::text("jump_space").replace("+1", "+1 … 9"),
                    "go to space 1 … 9",
                ),
                (shortcuts::text("last_space"), "back to the previous space"),
                (shortcuts::text("palette"), "search and run anything"),
                (shortcuts::text("board"), "the board: agents by state"),
                (shortcuts::text("sidebar"), "show or hide the sidebar"),
                (shortcuts::text("manual"), "the manual"),
            ],
        ),
        (
            "From anywhere in Windows",
            vec![(hk, "space switcher (Enter, → for tabs)")],
        ),
        (
            "Consoles",
            vec![
                ("Ctrl+C".into(), "copy the selection (else stop)"),
                ("Ctrl+V".into(), "paste (a picture too, for Claude)"),
                (
                    format!(
                        "{} / {} / {}",
                        shortcuts::text("font_bigger"),
                        shortcuts::text("font_smaller"),
                        shortcuts::text("font_reset")
                    ),
                    "bigger, smaller, normal text",
                ),
                ("Shift+drag".into(), "select while a program has the mouse"),
                ("Drop a file".into(), "type its path"),
                (
                    shortcuts::text("find"),
                    "find (Enter older, Shift+Enter newer)",
                ),
                ("Ctrl+click".into(), "open a link or file"),
                (
                    "Right-click a tab".into(),
                    "restart, close others, save output",
                ),
            ],
        ),
    ];
    // one table, so the descriptions line up across the sections
    egui::Grid::new("shortcuts")
        .num_columns(2)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for (title, rows) in groups {
                ui.label(RichText::new(title).small().color(theme::muted()));
                ui.end_row();
                for (k, what) in rows {
                    ui.label(RichText::new(k).monospace().color(theme::accent()));
                    ui.label(what);
                    ui.end_row();
                }
            }
        });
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
    if s.len() > 12 {
        format!("{}…", &s[..8])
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
        for t in std::mem::take(&mut self.temp_consoles) {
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
            self.settings
                .set_accounts(agentdeck_core::accounts::list(&self.cfg));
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
                self.settings
                    .set_accounts(agentdeck_core::accounts::list(&self.cfg));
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
            .filter(|t| self.cfg.pane_at(t).is_none())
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
                .filter(|(t, s)| s.exited() && self.crash_seen.contains(*t))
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

        let glass = theme::pal().glass;
        glass.backdrop(ui);
        egui::Panel::top("topbar")
            .exact_size(40.0 + 18.0 * theme::room())
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(glass.tint(theme::chrome(), 0.0))
                    .inner_margin(egui::Margin {
                        left: theme::m(18.0),
                        right: theme::m(12.0),
                        top: theme::m(16.0),
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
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
        if self.sidebar_slim {
            egui::Panel::left("spaces-slim")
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
        } else {
            egui::Panel::left("spaces")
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
                            top: theme::m(10.0),
                            // with the bottom bar, its footer row sits on the bar's line
                            bottom: if self.cfg.settings.bottom_bar {
                                bar_bottom() - 2
                            } else {
                                theme::m(16.0)
                            },
                        }),
                )
                .show(ui, |ui| {
                    ui.set_style(normal_style.clone());
                    self.sidebar(ui)
                });
        }
        if self.editor.is_some() {
            let mut outcome = editor::Outcome::Keep;
            egui::Panel::right("editor")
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
                            bottom: theme::m(14.0),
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
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    // leave room for the scrollbar so it never covers buttons or fields
                                    ui.set_max_width(ui.available_width() - 16.0);
                                    let cfg = self.cfg.clone();
                                    if let Some(ed) = &mut self.editor {
                                        outcome = match ed {
                                            editor::Editor::Space(d) => d.ui(ui, &cfg),
                                            editor::Editor::Pane(d) => d.ui(ui, &cfg),
                                            editor::Editor::Profiles(d) => d.ui(ui, &cfg),
                                            editor::Editor::Theme(d) => d.ui(ui),
                                            editor::Editor::Discover(d) => d.ui(ui, &cfg),
                                        };
                                    }
                                    // breathing room below the buttons at the end of the panel
                                    ui.add_space(24.0);
                                });
                        });
                });
            match outcome {
                editor::Outcome::Keep => {}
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
                editor::Outcome::UseTheme(name) => {
                    self.editor = None;
                    let n = name.clone();
                    self.edit(|c| c.settings.theme = n);
                    self.load_theme();
                    self.note(format!("theme '{name}' in use"), false);
                }
                editor::Outcome::SaveTheme(t) => {
                    if let Some(h) = self.home.clone() {
                        match agentdeck_core::theme::save(h.shared_dir(), &t) {
                            Ok(_) => {
                                self.editor = None;
                                let name = t.name.clone();
                                self.edit(|c| c.settings.theme = name);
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
                editor::Outcome::Save(c, msg) => {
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
        if self.cfg.settings.bottom_bar {
            // off the window's bottom edge by the same margin the panels keep
            egui::Panel::bottom("bottombar")
                .exact_size(30.0 + f32::from(bar_bottom()))
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(glass.tint(theme::chrome(), 1.0))
                        .inner_margin(egui::Margin {
                            left: 4,
                            right: theme::m(14.0),
                            top: 2,
                            bottom: bar_bottom(),
                        }),
                )
                .show(ui, |ui| self.bottom_bar(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(glass.tint(theme::chrome(), 0.0)).inner_margin(egui::Margin { left: 0, right: theme::m(14.0), top: 0, bottom: theme::m(14.0) }))
            .show(ui, |ui| {
              glass.panel_corner(ui);
              egui::Frame::new()
                .fill(glass.panel())
                .corner_radius(theme::panel_radius())
                .inner_margin(egui::Margin { left: theme::m(22.0), right: theme::m(22.0), top: theme::m(14.0), bottom: theme::m(18.0) })
                .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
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

        if self.palette.is_open() {
            let actions = palette::actions(&self.cfg, &self.running);
            if let Some(a) = self.palette.show(ui.ctx(), &actions) {
                a.run(self);
            }
        }
        if self.settings.open {
            let out = self.settings.show(ui.ctx());
            match &out {
                settings::Outcome::AddAccount(name, agent) => {
                    let mut c = self.cfg.clone();
                    match agentdeck_core::accounts::add(&mut c, name, *agent) {
                        Ok((n, dir)) => {
                            if self.save_config(c).is_ok() {
                                let d = self
                                    .cfg
                                    .profiles
                                    .get(&n)
                                    .and_then(|v| v.get(agent.var()))
                                    .cloned()
                                    .unwrap_or_else(|| dir.display().to_string());
                                match agentdeck_core::accounts::open_login(*agent, &d) {
                                    Ok(()) => self.note(
                                        format!("account {n} added: log in to {} in the window that opened", agent.name()),
                                        false,
                                    ),
                                    Err(e) => self.note(format!("account {n} added, but the login window: {e:#}"), true),
                                }
                            }
                        }
                        Err(e) => self.note(format!("{e:#}"), true),
                    }
                    self.settings
                        .set_accounts(agentdeck_core::accounts::list(&self.cfg));
                }
                settings::Outcome::LoginAccount(name, agent) => {
                    let dir = self
                        .cfg
                        .profiles
                        .get(name)
                        .and_then(|v| v.get(agent.var()))
                        .cloned();
                    match dir {
                        Some(d) => match agentdeck_core::accounts::open_login(*agent, &d) {
                            Ok(()) => self.note(
                                format!("log in to {} in the window that opened", agent.name()),
                                false,
                            ),
                            Err(e) => self.note(format!("{e:#}"), true),
                        },
                        None => {
                            self.note(format!("{name} has no {} login folder", agent.name()), true)
                        }
                    }
                }
                settings::Outcome::RefreshAccounts => {
                    // somebody may have just logged in: read the logins again
                    self.acct_cache.clear();
                    self.settings
                        .set_accounts(agentdeck_core::accounts::list(&self.cfg));
                }
                settings::Outcome::EditProfiles => {
                    self.settings.open = false;
                    self.editor = Some(editor::Editor::Profiles(editor::ProfilesDraft::new(
                        &self.cfg,
                    )));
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
                    if let Ok(exe) = std::env::current_exe() {
                        match autostart::sync_launch_with_windows(
                            self.cfg.settings.startup.launch_with_windows,
                            &exe,
                        ) {
                            Ok(()) => self.note("settings saved", false),
                            Err(e) => self.note(format!("launch with Windows: {e:#}"), true),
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
        self.drop_ui(ui.ctx(), hovering, drop_pos);
        if self.restart_dialog {
            self.restart_dialog_ui(ui.ctx());
        }
        if self.switcher.open {
            self.switcher_window(ui.ctx());
        }
        self.help.show(ui.ctx());
        self.rename_dialog(ui.ctx());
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

impl App {
    /// on_app_close: keep-running | stop-all | ask (only asks when something runs).
    fn handle_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.allow_close {
            return;
        }
        // × with "close to tray": hide instead (Quit in the tray menu really closes)
        if self.cfg.settings.startup.close_to_tray && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            notify::hide_to_tray();
            if !self.told_tray && !notify::paused() {
                self.told_tray = true;
                let ctx2 = ctx.clone();
                self.tray.toast(
                    &ctx2,
                    self.hwnd,
                    "",
                    "AgentDeck is still running",
                    "It's in the tray. Quit is in its menu.",
                );
            }
            return;
        }
        self.quitting = false;
        self.scan(true);
        match self.cfg.settings.startup.on_app_close {
            OnAppClose::KeepRunning => self.keep_consoles = true,
            OnAppClose::StopAll => {
                if let Some(l) = &mut self.live {
                    l.stop_space(None);
                }
            }
            OnAppClose::Ask if self.running.is_empty() => {}
            OnAppClose::Ask => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_dialog = true;
            }
        }
    }

    fn close_dialog_ui(&mut self, ctx: &egui::Context) {
        let n = self.running.len();
        let mut choice = 0;
        let resp = egui::Modal::new(egui::Id::unique("agentdeck-close"))
            .frame(crate::theme::modal_frame())
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new("Close AgentDeck?")
                        .size(crate::theme::fs(17.0))
                        .strong(),
                );
                ui.label(format!("{n} pane(s) are running."));
                let inside = self
                    .sessions
                    .values()
                    .filter(|s| !s.exited() && !s.is_hosted())
                    .count();
                let kept = self
                    .sessions
                    .values()
                    .filter(|s| !s.exited() && s.is_hosted())
                    .count();
                if kept > 0 {
                    ui.label(format!(
                        "If you keep them running, the {kept} console(s) in tabs carry on \
                         in the background and come back in their tabs when AgentDeck opens \
                         again."
                    ));
                }
                if inside > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{inside} of them run inside this window and will end with it."
                        ))
                        .color(theme::waiting()),
                    );
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if crate::glass::action(ui, egui::Button::new("Keep them running"), None)
                        .clicked()
                    {
                        choice = 1;
                    }
                    if crate::glass::action(ui, egui::Button::new("Stop all and quit"), None)
                        .clicked()
                    {
                        choice = 2;
                    }
                    if crate::glass::action(ui, egui::Button::new("Cancel"), None).clicked() {
                        choice = 3;
                    }
                });
            });
        if resp.should_close() && choice == 0 {
            choice = 3;
        }
        if choice == 2 {
            if let Some(l) = &mut self.live {
                l.stop_space(None);
            }
        }
        if choice == 1 || choice == 2 {
            self.keep_consoles = choice == 1;
        }
        if choice == 1 || choice == 2 {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if choice != 0 {
            self.close_dialog = false;
        }
    }
}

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
    Folder,
    Update,
    Doctor,
    Logs,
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
    EditSpace,
    Autostart,
}

/// What the top bar's tabs asked for.
enum TabAct {
    /// Show this tab.
    Show(String),
    /// Close it (a running program is stopped first).
    Close(String),
    /// Start this pane and show it.
    Start(String),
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

/// The buttons of a pane card: start/stop, its terminal, and a ⋯ menu for the rest.
/// In a right-to-left layout the menu ends up rightmost.
fn card_controls(
    ui: &mut egui::Ui,
    running: bool,
    autostart: bool,
    has_tab: bool,
    local: bool,
    web: bool,
    act: &mut Option<CardAct>,
) {
    chrome::flat_buttons(ui);
    ui.spacing_mut().button_padding = Vec2::new(9.0, 5.0);
    glass::button(ui, None, |ui| {
        ui.menu_button(RichText::new("⋯").size(crate::theme::fs(15.0)), |ui| {
            if ui.button("Edit pane").clicked() {
                *act = Some(CardAct::Edit);
            }
            let mut auto = autostart;
            if ui.checkbox(&mut auto, "Start with its space").changed() {
                *act = Some(CardAct::Autostart(auto));
            }
            ui.separator();
            if ui.button("Duplicate").clicked() {
                *act = Some(CardAct::Duplicate);
            }
            if ui
                .button(RichText::new("Delete pane…").color(theme::failed()))
                .clicked()
            {
                *act = Some(CardAct::Delete);
            }
        })
        .response
    });
    // always there: shows the terminal, or starts the pane first when it has none
    let tip = match (has_tab, web) {
        (true, true) => "Show its page",
        (false, true) => "Open its page",
        (true, false) => "Show its terminal",
        (false, false) => "Start it and show its terminal",
    };
    if glass::button(ui, None, |ui| ui.button(if web { "↗" } else { ">_" }))
        .on_hover_text(tip)
        .clicked()
    {
        *act = Some(if has_tab {
            CardAct::Open
        } else {
            CardAct::Start
        });
    }
    if local {
        // right to left: the folder ends up first, then the temporary terminal
        if glass::button(ui, None, |ui| ui.button("+_"))
            .on_hover_text("A temporary terminal in its folder (ends with its tab or the program)")
            .clicked()
        {
            *act = Some(CardAct::TempTerminal);
        }
        if glass::button(ui, None, |ui| ui.button("📁"))
            .on_hover_text("Open its folder")
            .clicked()
        {
            *act = Some(CardAct::Folder);
        }
    }
    if running {
        if glass::button(ui, Some(theme::failed()), |ui| {
            ui.button(RichText::new("■").size(crate::theme::fs(12.0)))
        })
        .on_hover_text("Stop (and its programs)")
        .clicked()
        {
            *act = Some(CardAct::Stop);
        }
    } else if glass::button(ui, Some(theme::running()), |ui| {
        ui.button(RichText::new("▶").size(crate::theme::fs(12.0)))
    })
    .on_hover_text("Start (with what it depends on)")
    .clicked()
    {
        *act = Some(CardAct::Start);
    }
}

/// The "collapse / expand sidebar" button: a small panel icon drawn by hand
/// (a rounded rectangle with the sidebar part filled).
fn sidebar_toggle(ui: &mut egui::Ui, collapsed: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 24.0), Sense::click());
    crate::glass::icon(ui, rect, &resp, 5.0);
    let col = if resp.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    let icon = egui::Rect::from_center_size(rect.center(), Vec2::new(16.0, 13.0));
    ui.painter().rect_stroke(
        icon,
        2.5,
        egui::Stroke::new(1.4, col),
        egui::StrokeKind::Inside,
    );
    let bar = egui::Rect::from_min_size(
        icon.min,
        Vec2::new(if collapsed { 5.0 } else { 7.0 }, icon.height()),
    );
    ui.painter().rect_filled(bar.shrink(2.0), 1.0, col);
    resp.on_hover_text(if collapsed {
        "Expand sidebar (Ctrl+B)"
    } else {
        "Collapse sidebar (Ctrl+B)"
    })
}

/// Shared by Overview cards and the active space.
fn pane_surface(ui: &egui::Ui, hot: bool) -> egui::Frame {
    let glass = theme::pal().glass;
    let radius = theme::panel_radius().min(12.0);
    let mut frame = egui::Frame::new()
        .fill(glass.tint(theme::card(), 1.0))
        .corner_radius(radius);
    if glass.enabled {
        let opacity = (if ui.visuals().dark_mode { 156.0 } else { 76.0 }) * glass.card_shadow;
        let mut color = Color32::from_black_alpha(opacity as u8);
        if hot && glass.card_glow > 0.0 {
            color = color.lerp_to_gamma(theme::accent(), glass.card_glow);
        }
        if glass.card_border > 0.0 {
            frame = frame.stroke(egui::Stroke::new(
                1.,
                theme::text().gamma_multiply(glass.card_border),
            ));
        }
        frame = frame.shadow(egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color,
        });
    }
    frame
}

fn pane_reflection(p: &egui::Painter, r: egui::Rect, strength: f32) {
    if theme::pal().glass.enabled {
        // A tapered reflection along the upper edge leaves the sides open.
        p.add(glass::reflection(
            r,
            theme::panel_radius().min(12.0),
            strength,
        ));
    }
}

/// One space row of the sidebar painted at `r` (also used for the row being dragged).
/// Returns where the edit gear goes.
#[allow(clippy::too_many_arguments)]
fn paint_space_row(
    ui: &egui::Ui,
    p: &egui::Painter,
    r: egui::Rect,
    s: &Space,
    selected: bool,
    hot: bool,
    live: usize,
    folded: usize,
) -> egui::Rect {
    let color = theme::hex(s.color.as_deref()).unwrap_or(theme::accent());
    let glass = theme::pal().glass;
    if glass.enabled && (selected || hot) {
        let mut surface = pane_surface(ui, hot);
        if !selected {
            surface = surface.fill(glass.tint(theme::hover(), 0.8));
        }
        p.add(surface.paint(r));
        let strength = if selected {
            glass::hover(ui, ui.make_persistent_id(("space-hover", &s.id)), hot)
        } else {
            glass.hover_opacity
        };
        p.rect_filled(
            r,
            theme::panel_radius().min(12.0),
            glass::wash(color, strength),
        );
        pane_reflection(p, r, strength);
    } else if selected || hot {
        p.rect_filled(
            r,
            theme::radius(),
            if selected {
                theme::selected()
            } else {
                theme::hover()
            },
        );
    }
    p.rect_filled(
        egui::Rect::from_center_size(r.left_center() + Vec2::new(16.0, 0.0), Vec2::splat(10.0)),
        3.0,
        color,
    );
    let badge = if live > 0 {
        format!("{live}")
    } else {
        String::new()
    };
    let badge_g = p.layout_no_wrap(
        badge,
        egui::FontId::proportional(crate::theme::fs(12.0)),
        theme::running(),
    );
    let badge_w = badge_g.size().x;
    // its tasks are hidden: say how many
    let fold_g = (folded > 0).then(|| {
        p.layout_no_wrap(
            format!("{folded} task{}", if folded == 1 { "" } else { "s" }),
            egui::FontId::proportional(crate::theme::fs(11.5)),
            theme::muted(),
        )
    });
    let fold_w = fold_g.as_ref().map_or(0.0, |g| g.size().x + 10.0);
    let gear_w = if hot && selected { 28.0 } else { 0.0 };
    let max_w = (r.width() - 32.0 - badge_w - gear_w - fold_w - 20.0).max(20.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        s.display_name().to_string(),
        egui::FontId::proportional(crate::theme::fs(14.0)),
        if selected {
            theme::text()
        } else {
            theme::text_dim()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let name_g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    p.galley(
        r.left_center() + Vec2::new(32.0, -name_g.size().y / 2.0),
        name_g,
        theme::text(),
    );
    p.galley(
        r.right_center() - Vec2::new(10.0 + badge_w, badge_g.size().y / 2.0),
        badge_g,
        theme::running(),
    );
    if let Some(g) = fold_g {
        let gap = if badge_w > 0.0 { 10.0 } else { 0.0 };
        let x = r.right() - 10.0 - badge_w - gap - gear_w - g.size().x;
        p.galley(
            egui::pos2(x, r.center().y - g.size().y / 2.0),
            g,
            theme::muted(),
        );
    }
    egui::Rect::from_center_size(
        r.right_center() - Vec2::new(14.0 + badge_w + if badge_w > 0.0 { 12.0 } else { 0.0 }, 0.0),
        Vec2::splat(24.0),
    )
}
