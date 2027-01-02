//! Terminals inside the window (milestone 5): a ConPTY per pane (via alacritty_terminal),
//! drawn on an egui painter with the theme's terminal colors and mono font.
//! Each session runs `agentdeck exec-pane <space>/<pane>`, the same supervisor used in
//! Windows Terminal tabs, so env, dependencies, pre-start and restart work the same.

use agentdeck_core::theme::TerminalColors;
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color as AColor, CursorShape, NamedColor, Rgb};
use eframe::egui::{self, text::LayoutJob, Color32, FontId, Rect, Sense, TextFormat, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Listener {
    ctx: egui::Context,
    exited: Arc<AtomicBool>,
    title: Arc<Mutex<Option<String>>>,
    writer: Arc<Mutex<Option<Out>>>,
    clipboard: Arc<Mutex<Option<String>>>,
    activity: Arc<Activity>,
    /// Replaying what a hosted console printed before: answers to the terminal queries in
    /// there are stale and must not reach the program.
    replaying: Arc<AtomicBool>,
    /// The window frame this console was last drawn in (see [`nudge`]).
    drawn: Arc<AtomicU64>,
}

/// The console has something new: redraw the window at once if the console is on screen
/// (drawn in the last frame or so), else only in a second, for its tab's badge. A console
/// printing in a tab nobody looks at (a dev server's log) would otherwise keep the whole
/// window redrawing all the time.
fn nudge(ctx: &egui::Context, drawn: &AtomicU64) {
    let shown = ctx
        .cumulative_frame_nr()
        .saturating_sub(drawn.load(Ordering::Relaxed))
        <= 1;
    if shown {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
}

/// Where keys and terminal answers go: the in-window ConPTY, or a console in the host.
#[derive(Clone)]
enum Out {
    Local(EventLoopSender),
    Hosted(Arc<crate::host::Conn>),
}

impl Out {
    fn input(&self, b: Vec<u8>) {
        match self {
            Out::Local(w) => {
                let _ = w.send(Msg::Input(b.into()));
            }
            Out::Hosted(c) => c.input(&b),
        }
    }
}

/// What a console has been up to, for attention badges and notifications.
#[derive(Default)]
pub struct Activity {
    /// The program rang the bell (BEL), not yet seen.
    pub bell: AtomicBool,
    /// Notifications the program asked for (OSC 9 / OSC 777), not yet shown.
    pub notes: Mutex<Vec<crate::osc_notify::Note>>,
    /// The program has rung the bell or sent a notification of its own: it says when it
    /// needs you, so AgentDeck stops guessing from its output.
    pub signals: AtomicBool,
    /// The status the program reports itself (OSC 7501), and that it changed since looked at.
    pub status: Mutex<Option<crate::osc_notify::State>>,
    pub status_new: AtomicBool,
    /// Milliseconds since `start` when something was last typed into it (0 = never).
    last_input_ms: std::sync::atomic::AtomicU64,
    /// Milliseconds since `start` when output last arrived.
    last_output_ms: std::sync::atomic::AtomicU64,
    /// Exit code of the program, once it ended (i32::MIN = unknown).
    exit_code: std::sync::atomic::AtomicI64,
    start: std::sync::OnceLock<std::time::Instant>,
    /// The connection to the console host broke while the program still ran (see
    /// `Session::lost`).
    lost: AtomicBool,
}

impl Activity {
    fn now_ms(&self) -> u64 {
        self.start
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis() as u64
    }
    fn touch(&self) {
        let t = self.now_ms();
        self.last_output_ms.store(t, Ordering::Relaxed);
    }
    /// Time since the console started.
    pub fn age(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.now_ms())
    }
    /// Time since the program last printed something.
    pub fn idle_for(&self) -> std::time::Duration {
        let now = self.now_ms();
        std::time::Duration::from_millis(
            now.saturating_sub(self.last_output_ms.load(Ordering::Relaxed)),
        )
    }
    /// How long before `at` the program last printed. Measured from one moment for every
    /// console, the differences between them don't change until one prints again, so lists
    /// ordered by it hold still.
    pub fn idle_at(&self, at: std::time::Instant) -> std::time::Duration {
        let _ = self.now_ms(); // the clock has started
        let start = self.start.get().copied().unwrap_or(at);
        let printed = std::time::Duration::from_millis(self.last_output_ms.load(Ordering::Relaxed));
        at.saturating_duration_since(start + printed)
    }
    /// Something was typed into it after this moment (ms on its own clock, see `now`).
    pub fn input_after(&self, ms: u64) -> bool {
        self.last_input_ms.load(Ordering::Relaxed) > ms
    }
    /// Changes whenever output arrives.
    pub fn output_stamp(&self) -> u64 {
        self.last_output_ms.load(Ordering::Relaxed)
    }
    /// Its clock, for `input_after`.
    pub fn now(&self) -> u64 {
        self.now_ms()
    }
    fn typed(&self) {
        let t = self.now_ms().max(1);
        self.last_input_ms.store(t, Ordering::Relaxed);
    }

    pub fn exit_code(&self) -> Option<i32> {
        match self.exit_code.load(Ordering::Relaxed) {
            i64::MIN => None,
            c => Some(c as i32),
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => self.activity.touch(),
            Event::Bell => {
                self.activity.bell.store(true, Ordering::Relaxed);
                self.activity.signals.store(true, Ordering::Relaxed);
            }
            Event::MouseCursorDirty | Event::CursorBlinkingChange => {}
            Event::Title(t) => {
                if let Ok(mut x) = self.title.lock() {
                    *x = Some(t);
                }
            }
            Event::ResetTitle => {
                if let Ok(mut x) = self.title.lock() {
                    *x = None;
                }
            }
            Event::PtyWrite(s) => {
                if !self.replaying.load(Ordering::Relaxed) {
                    if let Some(w) = self.writer.lock().ok().and_then(|w| w.clone()) {
                        w.input(s.into_bytes());
                    }
                }
            }
            // (not from replayed history: reopening a console must not change the clipboard)
            Event::ClipboardStore(_, s) if !self.replaying.load(Ordering::Relaxed) => {
                if let Ok(mut c) = self.clipboard.lock() {
                    *c = Some(s);
                }
            }
            Event::ChildExit(status) => {
                if let Some(code) = status.code() {
                    self.activity
                        .exit_code
                        .store(code as i64, Ordering::Relaxed);
                }
                self.exited.store(true, Ordering::SeqCst)
            }
            Event::Exit => self.exited.store(true, Ordering::SeqCst),
            _ => {}
        }
        nudge(&self.ctx, &self.drawn);
    }
}

pub struct Session {
    /// The window frame it was last drawn in: output from a console off screen redraws less.
    drawn: Arc<AtomicU64>,
    /// Take keyboard focus on the next frame (new tab, tab switch).
    pub want_focus: bool,
    /// Its program can't be reached just now (restarting, reconnecting): it takes no keys.
    pub held: bool,
    term: Arc<FairMutex<Term<Listener>>>,
    out: Out,
    exited: Arc<AtomicBool>,
    title: Arc<Mutex<Option<String>>>,
    clipboard: Arc<Mutex<Option<String>>>,
    /// Output, bell and exit code, for attention badges and notifications.
    pub activity: Arc<Activity>,
    cols: usize,
    lines: usize,
    /// A new size waiting to settle (see `fit`), and whether the first size was given yet.
    size_wait: Option<(usize, usize, std::time::Instant)>,
    sized: bool,
    scroll_acc: f32,
    selecting: bool,
    /// Button held down while the program has the mouse (for drag reports).
    mouse_down: Option<u8>,
    /// When text was last copied (for the "Copied" badge).
    copied_at: Option<std::time::Instant>,
    /// What the badge says ("Copied", or a longer hint shown a bit longer).
    badge: &'static str,
    /// Frame whose input was already handled (see `fresh` in `ui`).
    input_frame: Option<u64>,
    last_cell: Option<(usize, usize)>,
    /// Folder the program started in: relative paths in its output are from here.
    pub cwd: Option<PathBuf>,
    /// The find bar (Ctrl+Shift+F), while open.
    find: Option<Find>,
    /// What was typed into it since the window last asked (to type it into others too).
    typed: Vec<u8>,
    /// Something was typed on the current line (not yet sent with Enter or dropped with
    /// Ctrl+C): the window doesn't type its own commands into it then.
    pub line_dirty: bool,
    /// Ctrl+click on a file opens it in the editor at its line (Settings); set by the window.
    pub files_in_editor: bool,
    /// Which editor (Settings → Editor); set by the window.
    pub editor: String,
    /// A file was just opened from it (what to say in the status line).
    pub opened: Option<String>,
    /// A script was Ctrl+clicked in it: the window decides (ask, run, editor, folder).
    pub script_click: Option<PathBuf>,
    /// A picture was Ctrl+clicked in it: the window decides (ask, tab, app, folder).
    pub picture_click: Option<PathBuf>,
    /// Last path checked for Ctrl+click, and where it is (stat once, not every frame).
    link_cache: Option<(String, Option<PathBuf>)>,
    /// The last look for a path with spaces: (the text looked in, the column, what was found).
    spaced_cache: Option<(String, usize, Option<SpacedHit>)>,
    /// Whether paths exist, as asked while looking for paths with spaces (the text around the
    /// pointer changes as a console prints: the disk isn't asked again each frame).
    exists_cache: std::collections::HashMap<String, bool>,
    /// The cells of the rows shown, kept between frames to draw the next one into.
    rows_buf: Vec<Vec<(char, Color32, Color32, Flags)>>,
}

/// Search in the console's text, scrollback included.
#[derive(Default)]
struct Find {
    query: String,
    /// (line, column) of each match, oldest first; `len` characters long.
    hits: Vec<(i32, usize)>,
    len: usize,
    current: Option<usize>,
    /// What the hits were found for: the query, the output so far, and when.
    scanned: Option<(String, u64, std::time::Instant)>,
    /// Put the keyboard in the field on the next frame.
    focus: bool,
    /// The field had the keyboard last frame.
    has_focus: bool,
}

/// What a Ctrl+click opens.
enum Target {
    Url(String),
    /// A file or folder, and the line it pointed at.
    File(PathBuf, Option<u32>),
}

/// The text around `p` to look for a path with spaces in: the line before, its own line and the
/// line after, joined with a space where a program wrapped them (their padding and the next
/// line's indent dropped), with each character's cell, and where `p` is in it.
fn spaced_text(grid: &Grid<Cell>, p: Point) -> Option<(Vec<char>, Vec<Option<Point>>, usize)> {
    let top = -(grid.history_size() as i32);
    let bottom = grid.screen_lines() as i32 - 1;
    let (cur, cur_p) = logical_line(grid, p.line);
    let first = cur_p.first().map_or(p.line.0, |q| q.line.0);
    let last = cur_p.last().map_or(p.line.0, |q| q.line.0);
    let mut text: Vec<char> = Vec::new();
    let mut pts: Vec<Option<Point>> = Vec::new();
    let mut push = |chars: &[char], points: &[Point], trim_start: bool| {
        let mut a = 0;
        if trim_start {
            while a < chars.len() && chars[a] == ' ' {
                a += 1;
            }
        }
        let mut b = chars.len();
        while b > a && chars[b - 1] == ' ' {
            b -= 1;
        }
        if !text.is_empty() && a < b {
            text.push(' ');
            pts.push(None);
        }
        text.extend_from_slice(&chars[a..b]);
        pts.extend(points[a..b].iter().copied().map(Some));
    };
    // two lines before and three after: a long path in a narrow pane wraps over several
    let mut before = Vec::new();
    let mut l = first;
    for _ in 0..2 {
        if l <= top {
            break;
        }
        let (c, q) = logical_line(grid, Line(l - 1));
        l = q.first().map_or(l - 1, |x| x.line.0);
        before.push((c, q));
    }
    for (k, (c, q)) in before.iter().rev().enumerate() {
        push(c, q, k > 0);
    }
    push(&cur, &cur_p, true);
    let mut l = last;
    for _ in 0..3 {
        if l >= bottom {
            break;
        }
        let (c, q) = logical_line(grid, Line(l + 1));
        l = q.last().map_or(l + 1, |x| x.line.0);
        push(&c, &q, true);
    }
    let col = pts.iter().position(|q| *q == Some(p))?;
    Some((text, pts, col))
}

/// The text around a click with runs of neighbouring line breaks glued (no space): a program
/// that wraps its own lines can cut a path once, or twice in a narrow pane.
type Glued = (Vec<char>, Vec<Option<Point>>, usize);
fn glued_variants(text: &[char], pts: &[Option<Point>], p: Point) -> Vec<Glued> {
    let joins: Vec<usize> = (0..pts.len()).filter(|&i| pts[i].is_none()).collect();
    let mut out = Vec::new();
    for len in 1..=joins.len().min(3) {
        for w in joins.windows(len) {
            let keep: Vec<usize> = (0..pts.len()).filter(|i| !w.contains(i)).collect();
            let glued: Vec<char> = keep.iter().map(|&i| text[i]).collect();
            let gpts: Vec<Option<Point>> = keep.iter().map(|&i| pts[i]).collect();
            if let Some(gcol) = gpts.iter().position(|q| *q == Some(p)) {
                out.push((glued, gpts, gcol));
            }
        }
    }
    out
}

/// A file Windows opens better with its own app than with a code editor: pictures, documents,
/// media, archives, programs.
fn opens_in_its_app(f: &Path) -> bool {
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    // (not html or svg: those are source, for the editor; not programs: see runs_something)
    const APP: &[&str] = &[
        "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tif", "tiff", "heic", "avif", "psd",
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "epub",
        "mp4", "mov", "mkv", "avi", "webm", "wmv", "mp3", "wav", "flac", "ogg", "m4a", "aac",
        "zip", "7z", "rar", "gz", "tar", "iso",
    ];
    APP.contains(&ext.as_str())
}

/// A web address a browser opens from another program (not a browser's own chrome:// page).
fn is_web_url(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("file://")
}

/// The path with Windows' backslashes ("C:/x/y.png" → "C:\\x\\y.png"): Explorer and other
/// programs given forward slashes open the wrong thing.
pub fn windows_path(f: &Path) -> PathBuf {
    PathBuf::from(f.to_string_lossy().replace('/', "\\"))
}

/// A picture: shown in a tab, with its app or in its folder (asked).
pub fn is_picture(f: &Path) -> bool {
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "ico" | "avif"
    )
}

/// A script: text Windows runs on a double-click (.bat, .cmd, .ps1…).
pub fn is_script(f: &Path) -> bool {
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "bat" | "cmd" | "ps1" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "wsh" | "hta" | "reg"
    ) || (!cfg!(windows) && matches!(ext.as_str(), "sh" | "command"))
}

/// A file Windows would run (a program, script or shortcut) instead of showing.
fn runs_something(f: &Path) -> bool {
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    const RUNS: &[&str] = &[
        "exe",
        "msi",
        "com",
        "scr",
        "bat",
        "cmd",
        "ps1",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "hta",
        "lnk",
        "url",
        "jar",
        "reg",
        "cpl",
        "msc",
        "appref-ms",
    ];
    RUNS.contains(&ext.as_str())
}

/// A path with spaces found in console text: (start, end, the path, its line).
type SpacedHit = (usize, usize, String, Option<u32>);

/// Open a file Ctrl+clicked in a console: in the editor (Settings → Editor) at its line when
/// wanted and installed, else with Windows' default app (a folder opens in Explorer). Says
/// what it did, for the status line.
fn open_file(f: &Path, line: Option<u32>, editor: Option<&str>) -> String {
    // "C:/x/y.png" (as programs print it) given to Explorer opens a folder, not the file
    let f = &windows_path(f);
    let name = f
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| f.display().to_string());
    // code and text go to the editor; pictures, PDFs, media, Office files… open with their own
    // app (the editor would show a picture as a file to edit)
    // a program or shortcut (not a script: that's text, for the editor) goes to its folder
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let script = matches!(
        ext.as_str(),
        "bat" | "cmd" | "ps1" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "wsh" | "hta" | "reg"
    );
    let program = runs_something(f) && !script;
    if let Some(ed) = editor.filter(|_| f.is_file() && !opens_in_its_app(f) && !program) {
        if let Ok(said) = agentdeck_core::editors::open(ed, None, Some(f), line) {
            return said;
        }
    }
    // a program, script or shortcut is never run from a click on text a console printed:
    // shown selected in its folder instead
    if f.is_file() && runs_something(f) {
        let _ = agentdeck_core::util::reveal(f);
        return format!("Showing {name} in its folder (a program isn't run from a click)");
    }
    match agentdeck_core::util::open_path(f) {
        Ok(()) => format!("Opening {name}…"),
        Err(e) => e.to_string(),
    }
}

/// The text of the screen line `at` together with the lines it wraps into (one char per
/// cell), and where each char is.
fn logical_line(grid: &Grid<Cell>, at: Line) -> (Vec<char>, Vec<Point>) {
    let cols = grid.columns();
    let top = -(grid.history_size() as i32);
    let bottom = grid.screen_lines() as i32 - 1;
    let wraps = |l: i32| {
        grid[Line(l)][Column(cols - 1)]
            .flags
            .contains(Flags::WRAPLINE)
    };
    let mut start = at.0;
    while start > top && at.0 - start < 20 && wraps(start - 1) {
        start -= 1;
    }
    let mut end = at.0;
    while end < bottom && end - at.0 < 20 && wraps(end) {
        end += 1;
    }
    let mut chars = Vec::new();
    let mut points = Vec::new();
    for l in start..=end {
        let row = &grid[Line(l)];
        for c in 0..cols {
            let cell = &row[Column(c)];
            chars.push(if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                ' '
            } else {
                cell.c
            });
            points.push(Point::new(Line(l), Column(c)));
        }
    }
    (chars, points)
}

/// One screen line as characters, one per cell.
fn row_chars(grid: &Grid<Cell>, l: i32) -> Vec<char> {
    let row = &grid[Line(l)];
    (0..grid.columns())
        .map(|c| {
            let cell = &row[Column(c)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                ' '
            } else {
                cell.c
            }
        })
        .collect()
}

/// The size the last console was drawn at (columns, lines). New consoles start with it: one
/// started behind another tab would otherwise be resized when first shown, and PowerShell then
/// types over its own prompt.
static LAST_SIZE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(100 << 32 | 30);

pub fn last_size() -> (usize, usize) {
    let v = LAST_SIZE.load(Ordering::Relaxed);
    ((v >> 32) as usize, (v & 0xffff_ffff) as usize)
}

pub fn set_last_size(cols: usize, lines: usize) {
    let v = (cols.clamp(10, 1000) as u64) << 32 | lines.clamp(3, 1000) as u64;
    LAST_SIZE.store(v, Ordering::Relaxed);
}

impl Session {
    /// Start `program args…` in a new ConPTY.
    pub fn spawn(
        ctx: &egui::Context,
        _target: &str,
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: HashMap<String, String>,
    ) -> anyhow::Result<Session> {
        let (cols, lines) = last_size();
        let exited = Arc::new(AtomicBool::new(false));
        let title = Arc::new(Mutex::new(None));
        let writer = Arc::new(Mutex::new(None));
        let clipboard = Arc::new(Mutex::new(None));
        let activity = Arc::new(Activity::default());
        activity.exit_code.store(i64::MIN, Ordering::Relaxed);
        activity.touch();
        let drawn = Arc::new(AtomicU64::new(0));
        let listener = Listener {
            replaying: Arc::new(AtomicBool::new(false)),
            drawn: drawn.clone(),
            activity: activity.clone(),
            ctx: ctx.clone(),
            exited: exited.clone(),
            title: title.clone(),
            writer: writer.clone(),
            clipboard: clipboard.clone(),
        };
        let mut env = env;
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
        let options = tty::Options {
            shell: Some(tty::Shell::new(
                program.display().to_string(),
                args.to_vec(),
            )),
            working_directory: Some(cwd.to_path_buf()),
            drain_on_exit: true,
            env,
            #[cfg(windows)]
            escape_args: true,
        };
        let size = WindowSize {
            num_lines: lines as u16,
            num_cols: cols as u16,
            cell_width: 8,
            cell_height: 16,
        };
        let pty = tty::new(&options, size, 0)?;
        let config = Config {
            scrolling_history: 10_000,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &TermSize::new(cols, lines),
            listener.clone(),
        )));
        let event_loop = EventLoop::new(term.clone(), listener, pty, true, false)?;
        let sender = event_loop.channel();
        if let Ok(mut w) = writer.lock() {
            *w = Some(Out::Local(sender.clone()));
        }
        let _ = event_loop.spawn();
        Ok(Session {
            drawn,
            want_focus: true,
            held: false,
            term,
            out: Out::Local(sender),
            exited,
            title,
            clipboard,
            activity,
            cols,
            lines,
            size_wait: None,
            sized: false,
            scroll_acc: 0.0,
            selecting: false,
            mouse_down: None,
            copied_at: None,
            badge: "Copied",
            input_frame: None,
            last_cell: None,
            cwd: None,
            find: None,
            typed: Vec::new(),
            line_dirty: false,
            files_in_editor: true,
            editor: "code".into(),
            opened: None,
            script_click: None,
            picture_click: None,
            link_cache: None,
            spaced_cache: None,
            exists_cache: Default::default(),
            rows_buf: Vec::new(),
        })
    }

    /// Start `program args…` in the console host (it outlives this window), or with
    /// `program` None connect to the console the host already has for `target`.
    pub fn hosted(
        ctx: &egui::Context,
        home: &Path,
        target: &str,
        program: Option<(&Path, &[String], &Path)>,
    ) -> anyhow::Result<Session> {
        let (cols, lines) = last_size();
        let (conn, mut reader) =
            crate::host::Conn::open(home, target, program, cols as u16, lines as u16)?;
        let conn = Arc::new(conn);
        let exited = Arc::new(AtomicBool::new(false));
        let title = Arc::new(Mutex::new(None));
        let clipboard = Arc::new(Mutex::new(None));
        let activity = Arc::new(Activity::default());
        activity.exit_code.store(i64::MIN, Ordering::Relaxed);
        activity.touch();
        let replaying = Arc::new(AtomicBool::new(true));
        let drawn = Arc::new(AtomicU64::new(0));
        let listener = Listener {
            drawn: drawn.clone(),
            ctx: ctx.clone(),
            exited: exited.clone(),
            title: title.clone(),
            writer: Arc::new(Mutex::new(Some(Out::Hosted(conn.clone())))),
            clipboard: clipboard.clone(),
            activity: activity.clone(),
            replaying: replaying.clone(),
        };
        let config = Config {
            scrolling_history: 10_000,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &TermSize::new(cols, lines),
            listener,
        )));
        // the first frame says whether it worked
        reader
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .ok();
        let first = crate::host::read_frame(&mut reader)?;
        if first.0 == crate::host::REPLY {
            let msg: String = serde_json::from_slice(&first.1).unwrap_or_default();
            anyhow::bail!("console host: {msg}");
        }
        reader.set_read_timeout(None).ok();
        let (t2, ctx2, ex2, act2) = (term.clone(), ctx.clone(), exited.clone(), activity.clone());
        let drawn2 = drawn.clone();
        std::thread::spawn(move || {
            let mut parser: alacritty_terminal::vte::ansi::Processor =
                alacritty_terminal::vte::ansi::Processor::new();
            let mut scanner = crate::osc_notify::Scanner::default();
            let mut frame = Ok(first);
            loop {
                let (kind, data) = match frame {
                    Ok(f) => f,
                    Err(_) => {
                        // the connection broke, not the program: close it for good (so the
                        // host stops counting this window as watching) and let the window
                        // reconnect, or call it ended if the console is gone
                        let _ = reader.shutdown(std::net::Shutdown::Both);
                        if !ex2.load(Ordering::SeqCst) {
                            act2.lost.store(true, Ordering::SeqCst);
                        }
                        ctx2.request_repaint();
                        break;
                    }
                };
                match kind {
                    crate::host::OUTPUT => {
                        // notifications the terminal library would drop (not old ones replayed)
                        let notes = scanner.feed(&data);
                        parser.advance(&mut *t2.lock(), &data);
                        // its own status: the last one counts, also from the replay (that's
                        // where it is now), but only a live one is news
                        if let Some(st) = scanner.take_state() {
                            if let Ok(mut s) = act2.status.lock() {
                                *s = Some(st);
                            }
                            act2.signals.store(true, Ordering::Relaxed);
                            if !replaying.load(Ordering::Relaxed) {
                                act2.status_new.store(true, Ordering::Relaxed);
                            }
                        }
                        if !replaying.load(Ordering::Relaxed) {
                            act2.touch();
                            if !notes.is_empty() {
                                if let Ok(mut n) = act2.notes.lock() {
                                    n.extend(notes);
                                    act2.signals.store(true, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    crate::host::REPLAYED => replaying.store(false, Ordering::Relaxed),
                    crate::host::EXIT if data.len() == 4 => {
                        let code = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                        act2.exit_code.store(code as i64, Ordering::Relaxed);
                        ex2.store(true, Ordering::SeqCst);
                    }
                    _ => {}
                }
                nudge(&ctx2, &drawn2);
                frame = crate::host::read_frame(&mut reader);
            }
        });
        Ok(Session {
            drawn,
            want_focus: true,
            held: false,
            term,
            out: Out::Hosted(conn),
            exited,
            title,
            clipboard,
            activity,
            cols,
            lines,
            size_wait: None,
            sized: false,
            scroll_acc: 0.0,
            selecting: false,
            mouse_down: None,
            copied_at: None,
            badge: "Copied",
            input_frame: None,
            last_cell: None,
            cwd: None,
            find: None,
            typed: Vec::new(),
            line_dirty: false,
            files_in_editor: true,
            editor: "code".into(),
            opened: None,
            script_click: None,
            picture_click: None,
            link_cache: None,
            spaced_cache: None,
            exists_cache: Default::default(),
            rows_buf: Vec::new(),
        })
    }

    /// The tab is being closed: end its program (a hosted console would otherwise live on).
    pub fn close(&self) {
        if let Out::Hosted(c) = &self.out {
            c.close();
        }
    }

    /// End a console of this window's own, keeping what it showed.
    pub fn kill(&self) {
        if let Out::Local(w) = &self.out {
            let _ = w.send(Msg::Shutdown);
            self.mark_ended();
        }
    }

    /// Runs in the console host (survives a restart of the window).
    pub fn is_hosted(&self) -> bool {
        matches!(self.out, Out::Hosted(_))
    }

    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    /// The connection to the console host broke, but the program may still run there: the
    /// window reconnects (or calls it ended with `mark_ended` if the console is gone).
    pub fn lost(&self) -> bool {
        self.activity.lost.load(Ordering::SeqCst) && !self.exited()
    }

    pub fn mark_ended(&self) {
        self.exited.store(true, Ordering::SeqCst);
    }

    /// The title its program gave the console. Not ours: a console that was never given one
    /// is titled with the path of the AgentDeck process that runs it, which says nothing.
    pub fn title(&self) -> Option<String> {
        let t = self.title.lock().ok().and_then(|t| t.clone())?;
        let low = t.to_lowercase();
        let ours = low.ends_with("agentdeck.exe") || low.ends_with("agentdeck");
        (!ours).then_some(t)
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let b: Vec<u8> = bytes.into();
        if !b.is_empty() && !self.exited() {
            self.activity.typed();
            self.out.input(b);
        }
    }

    /// Text of the last `n` lines (screen + scrollback), for "ready when output matches".
    pub fn recent_text(&self, n: usize) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let top = grid.screen_lines() as i32 - 1;
        let from = (top - n as i32 + 1).max(-(grid.history_size() as i32));
        let mut out = String::new();
        for l in from..=top {
            let row = &grid[Line(l)];
            for c in 0..grid.columns() {
                out.push(row[Column(c)].c);
            }
            out.push('\n');
        }
        out
    }

    /// `recent_text` as the program wrote it: a line that wrapped on screen is one line.
    pub fn recent_lines(&self, n: usize) -> String {
        use alacritty_terminal::term::cell::Flags;
        let term = self.term.lock();
        let grid = term.grid();
        let top = grid.screen_lines() as i32 - 1;
        let from = (top - n as i32 + 1).max(-(grid.history_size() as i32));
        let mut out = String::new();
        for l in from..=top {
            let row = &grid[Line(l)];
            for c in 0..grid.columns() {
                out.push(row[Column(c)].c);
            }
            let last = &row[Column(grid.columns() - 1)];
            if !last.flags.contains(Flags::WRAPLINE) {
                out.push('\n');
            }
        }
        out
    }

    /// Open the find bar (or put the keyboard back in it).
    pub fn open_find(&mut self) {
        self.find.get_or_insert_with(Find::default).focus = true;
    }

    /// What was typed into it since the last call.
    pub fn take_typed(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.typed)
    }

    /// Everything it printed, scrollback included, as plain text (wrapped lines joined).
    pub fn all_text(&self) -> String {
        grid_text(self.term.lock().grid())
    }

    /// The link under `p` (a point on the grid), if any and if it leads somewhere.
    fn link_at(&mut self, p: Point) -> Option<(Vec<Point>, Target)> {
        let (chars, points) = {
            let term = self.term.lock();
            logical_line(term.grid(), p.line)
        };
        let i = points.iter().position(|q| *q == p)?;
        if let Some(f) = crate::console_text::link_at(&chars, i) {
            let target = match f.link {
                crate::console_text::Link::Url(u) => Some(Target::Url(u)),
                crate::console_text::Link::Path { path, line } => {
                    let hit = match &self.link_cache {
                        Some((k, v)) if *k == path => v.clone(),
                        _ => {
                            let v = crate::console_text::resolve(&path, self.cwd.as_deref());
                            self.link_cache = Some((path, v.clone()));
                            v
                        }
                    };
                    hit.map(|h| Target::File(h, line))
                }
            };
            if let Some(t) = target {
                return Some((points[f.start..f.end].to_vec(), t));
            }
        }
        // a full path with spaces ("C:\My Project\notes.txt"), maybe wrapped onto the next
        // line by the program (Claude Code wraps its own lines, indenting the rest)
        self.spaced_path_at(p)
    }

    /// A full Windows path with spaces around `p`: the line before, this one and the next joined
    /// with a space where a program wrapped them, then the longest stretch that exists.
    fn spaced_path_at(&mut self, p: Point) -> Option<(Vec<Point>, Target)> {
        let (text, pts, col) = {
            let term = self.term.lock();
            spaced_text(term.grid(), p)?
        };
        // also the lines glued without the space: a program that wraps its own lines can cut a
        // path with no spaces in it anywhere ("…exec-4a05-" / "f144-….png")
        if let Some(hit) = self.spaced_lookup(&text, &pts, col) {
            return Some(hit);
        }
        for (glued, gpts, gcol) in glued_variants(&text, &pts, p) {
            if let Some(hit) = self.spaced_lookup(&glued, &gpts, gcol) {
                return Some(hit);
            }
        }
        None
    }

    /// The longest existing full path around `col` in `text` (cached for the same text).
    fn spaced_lookup(
        &mut self,
        text: &[char],
        pts: &[Option<Point>],
        col: usize,
    ) -> Option<(Vec<Point>, Target)> {
        let key: String = text.iter().collect();
        let found = match &self.spaced_cache {
            Some((k, c, v)) if *k == key && *c == col => v.clone(),
            _ => {
                if self.exists_cache.len() > 512 {
                    self.exists_cache.clear();
                }
                let memo = std::cell::RefCell::new(std::mem::take(&mut self.exists_cache));
                let exists = |s: &str| {
                    if let Some(&e) = memo.borrow().get(s) {
                        return e;
                    }
                    let e = std::path::Path::new(s).exists();
                    memo.borrow_mut().insert(s.to_string(), e);
                    e
                };
                // a full path, else one relative to the console's folder (agents print those:
                // "Space Race 3 (Gold Edition)/art/logo.png")
                let v = crate::console_text::spaced_path_at(text, col, exists).or_else(|| {
                    let cwd = self.cwd.as_deref()?;
                    let join = |s: &str| cwd.join(s).to_string_lossy().to_string();
                    crate::console_text::relative_spaced_path_at(text, col, |s| exists(&join(s)))
                        .map(|(a, b, p, l)| (a, b, join(&p), l))
                });
                self.exists_cache = memo.into_inner();
                self.spaced_cache = Some((key, col, v.clone()));
                v
            }
        };
        let (a, b, path, line) = found?;
        let cells: Vec<Point> = pts[a..b].iter().flatten().copied().collect();
        Some((cells, Target::File(PathBuf::from(path), line)))
    }

    /// Scroll so grid line `l` is on screen (about in the middle), if it isn't.
    fn show_line(&self, l: i32) {
        let mut t = self.term.lock();
        let lines = t.screen_lines() as i32;
        let hist = t.grid().history_size() as i32;
        let cur = t.grid().display_offset() as i32;
        if l < -cur || l > lines - 1 - cur {
            let want = (lines / 2 - l).clamp(0, hist);
            t.scroll_display(Scroll::Delta(want - cur));
        }
    }

    /// Find again when the query or the output changed (output: at most a few times a second).
    fn rescan(&mut self) {
        let stamp = self.activity.output_stamp();
        let Some(f) = self.find.as_mut() else {
            return;
        };
        let fresh_query = f.scanned.as_ref().is_none_or(|(q, _, _)| *q != f.query);
        let stale = f.scanned.as_ref().is_some_and(|(_, s, at)| {
            *s != stamp && at.elapsed() > std::time::Duration::from_millis(300)
        });
        if !fresh_query && !stale {
            return;
        }
        let q: Vec<char> = f.query.chars().collect();
        let mut hits = Vec::new();
        if !q.is_empty() {
            let term = self.term.lock();
            let grid = term.grid();
            for l in -(grid.history_size() as i32)..grid.screen_lines() as i32 {
                for c in crate::console_text::find_in(&row_chars(grid, l), &q) {
                    hits.push((l, c));
                }
            }
        }
        f.len = q.len();
        f.scanned = Some((f.query.clone(), stamp, std::time::Instant::now()));
        if fresh_query {
            // a new search starts at the newest match
            f.current = hits.len().checked_sub(1);
            f.hits = hits;
            if let Some(&(l, _)) = f.current.and_then(|i| f.hits.get(i)) {
                self.show_line(l);
            }
        } else {
            f.current = f.current.map(|c| c.min(hits.len().saturating_sub(1)));
            f.hits = hits;
        }
    }

    /// Go to the next (`+1`, newer) or previous (`-1`, older) match.
    fn step_find(&mut self, by: i32) {
        let Some(f) = self.find.as_mut() else {
            return;
        };
        if f.hits.is_empty() {
            return;
        }
        let n = f.hits.len() as i32;
        let c = f.current.map_or(n - 1, |c| c as i32);
        let next = (c + by).rem_euclid(n) as usize;
        f.current = Some(next);
        let l = f.hits[next].0;
        self.show_line(l);
    }

    /// Take the size the console has room for, once it stops changing: a window or panel
    /// being dragged changes it every frame, and each change makes a full-screen program
    /// (Claude Code) redraw, which leaves stray copies of its screen in the history.
    fn fit(&mut self, ctx: &egui::Context, cols: usize, lines: usize, cell: Vec2) {
        const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);
        if cols == self.cols && lines == self.lines {
            self.size_wait = None;
            self.sized = true;
            return;
        }
        if !self.sized {
            self.sized = true;
            self.resize(cols, lines, cell);
            return;
        }
        let now = std::time::Instant::now();
        match self.size_wait {
            Some((c, l, since)) if c == cols && l == lines => {
                if now.duration_since(since) >= SETTLE {
                    self.size_wait = None;
                    self.resize(cols, lines, cell);
                } else {
                    ctx.request_repaint_after(SETTLE - now.duration_since(since));
                }
            }
            _ => {
                self.size_wait = Some((cols, lines, now));
                ctx.request_repaint_after(SETTLE);
            }
        }
    }

    fn resize(&mut self, cols: usize, lines: usize, cell: Vec2) {
        if cols == self.cols && lines == self.lines {
            return;
        }
        self.cols = cols;
        self.lines = lines;
        set_last_size(cols, lines);
        self.term.lock().resize(TermSize::new(cols, lines));
        match &self.out {
            Out::Local(w) => {
                let _ = w.send(Msg::Resize(WindowSize {
                    num_lines: lines as u16,
                    num_cols: cols as u16,
                    cell_width: cell.x.round().max(1.0) as u16,
                    cell_height: cell.y.round().max(1.0) as u16,
                }));
            }
            Out::Hosted(c) => c.resize(cols as u16, lines as u16),
        }
    }

    /// Draw the terminal filling the available space and handle its input.
    /// `accent`: the pane's color, used for the frame (strong when focused).
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        colors: &TerminalColors,
        font_size: f32,
        family: egui::FontFamily,
        accent: Color32,
    ) {
        let font = FontId::new(font_size, family);
        // egui may run the same frame twice (a "discarded" pass) with the same input; only
        // the first pass may send keys, pastes and mouse reports, or they arrive twice
        let frame = ui.ctx().cumulative_frame_nr();
        self.drawn.store(frame, Ordering::Relaxed);
        let fresh = self.input_frame != Some(frame);
        self.input_frame = Some(frame);
        let cell = {
            let g = ui
                .painter()
                .layout_no_wrap("MMMMMMMMMM".into(), font.clone(), Color32::WHITE);
            Vec2::new(g.size().x / 10.0, g.size().y)
        };
        let avail = ui.available_size();
        let (rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        let pad = 12.0; // room between the text and the colored frame
        let bar_w = 10.0;
        let inner = rect.shrink(pad);
        let inner =
            egui::Rect::from_min_max(inner.min, egui::pos2(inner.max.x - bar_w, inner.max.y));
        let cols = ((inner.width() / cell.x).floor() as usize).max(10);
        let lines = ((inner.height() / cell.y).floor() as usize).max(3);
        self.fit(ui.ctx(), cols, lines, cell);

        let id = resp.id;
        // which console this is, wherever it is drawn
        let me = std::sync::Arc::as_ptr(&self.term) as *const () as usize;
        if self.held {
            // it had the keyboard: it takes it back once it is reachable again
            if resp.has_focus() {
                resp.surrender_focus();
                self.want_focus = true;
            }
        } else if resp.clicked() || resp.drag_started() || self.want_focus {
            resp.request_focus();
            self.want_focus = false;
        } else if had_keyboard_last(ui, me) && nobody_has_keyboard(ui) {
            // a dialog, the search box or the board let go of the keyboard: back to where it was
            resp.request_focus();
        }
        let focused = resp.has_focus();
        if focused {
            ui.data_mut(|d| d.insert_temp(last_console(), me));
        }
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }

        // find in this console (Ctrl+Shift+F by default)
        let find_focused = self.find.as_ref().is_some_and(|f| f.has_focus);
        if (focused || find_focused) && fresh && crate::shortcuts::pressed(ui, "find") {
            self.open_find();
        }

        let pal = Palette::new(colors);
        let point_at = |pos: egui::Pos2, display_offset: usize| -> (Point, Side) {
            let x = ((pos.x - inner.left()) / cell.x).max(0.0);
            let y = ((pos.y - inner.top()) / cell.y).max(0.0);
            let col = (x as usize).min(cols - 1);
            let line = (y as usize).min(lines - 1) as i32 - display_offset as i32;
            let side = if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            };
            (Point::new(Line(line), Column(col)), side)
        };

        // Ctrl + pointer over a URL or an existing file: underline it, click opens it
        let link = if ui.input(|i| i.modifiers.ctrl) {
            ui.input(|i| i.pointer.hover_pos())
                .filter(|p| inner.contains(*p) && resp.hovered())
                .and_then(|p| {
                    let off = self.term.lock().grid().display_offset();
                    self.link_at(point_at(p, off).0)
                })
        } else {
            None
        };
        // the text cursor where a drag selects (not where the program has the mouse, unless
        // Shift is held: then a drag selects there too)
        if link.is_none() && resp.hovered() {
            let program_mouse = self.term.lock().mode().intersects(TermMode::MOUSE_MODE);
            if !program_mouse || ui.input(|i| i.modifiers.shift) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
        }
        if let Some((_, target)) = &link {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if fresh && resp.clicked() {
                match target {
                    // a browser's own page (chrome://settings…): browsers don't let another
                    // program open those, so it's copied to paste in the address bar
                    Target::Url(u) if !is_web_url(u) => {
                        ui.ctx().copy_text(u.clone());
                        self.badge = "Copied: paste it in the browser's address bar";
                        self.badge = "Copied";
                        self.copied_at = Some(std::time::Instant::now());
                    }
                    Target::Url(u) => ui.ctx().open_url(egui::OpenUrl::new_tab(u)),
                    // a script: the window asks what to do (or does what Settings says)
                    Target::File(f, _) if f.is_file() && is_script(f) => {
                        self.script_click = Some(windows_path(f));
                    }
                    Target::File(f, _) if f.is_file() && is_picture(f) => {
                        self.picture_click = Some(windows_path(f));
                    }
                    Target::File(f, line) => {
                        self.opened = Some(open_file(
                            f,
                            *line,
                            self.files_in_editor.then_some(self.editor.as_str()),
                        ));
                    }
                }
            }
        }

        // ---------- input
        {
            let mut term = self.term.lock();
            let display_offset = term.grid().display_offset();
            let mode_now = *term.mode();
            let shift = ui.input(|i| i.modifiers.shift);
            // The program asked for the mouse (menus, lists, buttons in full-screen apps):
            // send it the clicks, drags and moves. Shift + mouse still selects text here.
            if mode_now.intersects(TermMode::MOUSE_MODE) && !shift && link.is_none() {
                let events = if fresh {
                    ui.input(|i| i.events.clone())
                } else {
                    Vec::new()
                };
                for ev in events {
                    match ev {
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers,
                        } if inner.contains(pos) || (!pressed && self.mouse_down.is_some()) => {
                            let b = match button {
                                egui::PointerButton::Primary => 0,
                                egui::PointerButton::Middle => 1,
                                egui::PointerButton::Secondary => 2,
                                _ => continue,
                            };
                            let (pt, _) = point_at(pos, 0);
                            let (c, r) = (pt.column.0 + 1, (pt.line.0 + 1).max(1) as usize);
                            self.mouse_down = if pressed { Some(b) } else { None };
                            self.last_cell = Some((c, r));
                            self.write(mouse_seq(mode_now, b + mods(modifiers), c, r, !pressed));
                        }
                        egui::Event::PointerMoved(pos) if inner.contains(pos) => {
                            let (pt, _) = point_at(pos, 0);
                            let cell_now = (pt.column.0 + 1, (pt.line.0 + 1).max(1) as usize);
                            if self.last_cell == Some(cell_now) {
                                continue;
                            }
                            self.last_cell = Some(cell_now);
                            let m = ui.input(|i| i.modifiers);
                            match self.mouse_down {
                                // drag (needs button-event or any-event tracking)
                                Some(b)
                                    if mode_now.intersects(
                                        TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION,
                                    ) =>
                                {
                                    self.write(mouse_seq(
                                        mode_now,
                                        32 + b + mods(m),
                                        cell_now.0,
                                        cell_now.1,
                                        false,
                                    ));
                                }
                                // plain movement (any-event tracking only)
                                None if mode_now.contains(TermMode::MOUSE_MOTION) => {
                                    self.write(mouse_seq(
                                        mode_now,
                                        35 + mods(m),
                                        cell_now.0,
                                        cell_now.1,
                                        false,
                                    ));
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                if resp.clicked() || resp.secondary_clicked() {
                    term.selection = None;
                }
                // a drag here goes to the program (it asked for the mouse): say how to select
                if fresh && resp.drag_started_by(egui::PointerButton::Primary) {
                    self.badge = "The program has the mouse: Shift+drag selects text";
                    self.copied_at = Some(std::time::Instant::now());
                }
            } else {
                // selection with the mouse: drag = characters, double click = word,
                // triple click = line; the text is copied as soon as you let go
                let mut copy_now = false;
                if resp.triple_clicked() || resp.double_clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let (p, side) = point_at(pos, display_offset);
                        let kind = if resp.triple_clicked() {
                            SelectionType::Lines
                        } else {
                            SelectionType::Semantic
                        };
                        let mut sel = Selection::new(kind, p, side);
                        sel.update(p, side);
                        term.selection = Some(sel);
                        copy_now = true;
                    }
                } else if resp.drag_started() {
                    // from where the button went down: a drag is only noticed a few pixels
                    // later, which would leave out the first character
                    let origin = ui
                        .input(|i| i.pointer.press_origin())
                        .or(resp.interact_pointer_pos());
                    if let Some(pos) = origin {
                        let (p, side) = point_at(pos, display_offset);
                        term.selection = Some(Selection::new(SelectionType::Simple, p, side));
                        self.selecting = true;
                    }
                } else if resp.dragged() && self.selecting {
                    if let (Some(pos), Some(sel)) =
                        (resp.interact_pointer_pos(), term.selection.as_mut())
                    {
                        let (p, side) = point_at(pos, display_offset);
                        sel.update(p, side);
                    }
                } else if resp.clicked() {
                    term.selection = None;
                }
                // checked on its own: on the release frame egui may still report dragged()
                if resp.drag_stopped() && self.selecting {
                    self.selecting = false;
                    copy_now = true;
                }
                if copy_now {
                    if let Some(t) = term.selection_to_string().filter(|t| !t.trim().is_empty()) {
                        ui.ctx().copy_text(t);
                        self.badge = "Copied";
                        self.copied_at = Some(std::time::Instant::now());
                    }
                }
                // right click: copy the selection, or paste when there is none (like Windows Terminal)
                if fresh && resp.secondary_clicked() {
                    resp.request_focus();
                    match term.selection_to_string().filter(|t| !t.is_empty()) {
                        Some(t) => {
                            ui.ctx().copy_text(t);
                            self.badge = "Copied";
                            self.copied_at = Some(std::time::Instant::now());
                            term.selection = None;
                        }
                        None => ui
                            .ctx()
                            .send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                    }
                }
            }
            // mouse wheel, like real terminals:
            // - the program asked for mouse events → send it wheel events (SGR or classic)
            // - full-screen program with "alternate scroll" → arrow keys
            // - otherwise → scroll our own history (never arrows: shells and agents read those
            //   as "previous command / previous message")
            if resp.hovered() {
                let dy = if fresh {
                    ui.input(|i| i.smooth_scroll_delta.y)
                } else {
                    0.0
                };
                if dy != 0.0 {
                    self.scroll_acc += dy / cell.y;
                    let n = self.scroll_acc.trunc() as i32;
                    if n != 0 {
                        self.scroll_acc -= n as f32;
                        let mode = *term.mode();
                        if mode.intersects(TermMode::MOUSE_MODE) {
                            let (col, row) = ui
                                .input(|i| i.pointer.hover_pos())
                                .map(|p| {
                                    let (pt, _) = point_at(p, 0);
                                    (pt.column.0 + 1, (pt.line.0 + 1).max(1) as usize)
                                })
                                .unwrap_or((1, 1));
                            let button = if n > 0 { 64 } else { 65 };
                            for _ in 0..n.unsigned_abs() {
                                let seq = if mode.contains(TermMode::SGR_MOUSE) {
                                    format!("\x1b[<{button};{col};{row}M").into_bytes()
                                } else {
                                    vec![
                                        0x1b,
                                        b'[',
                                        b'M',
                                        32 + button as u8,
                                        (32 + col.min(223)) as u8,
                                        (32 + row.min(223)) as u8,
                                    ]
                                };
                                self.write(seq);
                            }
                        } else if mode.contains(TermMode::ALT_SCREEN)
                            && mode.contains(TermMode::ALTERNATE_SCROLL)
                        {
                            let seq: &[u8] = match (n > 0, mode.contains(TermMode::APP_CURSOR)) {
                                (true, true) => b"\x1bOA",
                                (true, false) => b"\x1b[A",
                                (false, true) => b"\x1bOB",
                                (false, false) => b"\x1b[B",
                            };
                            for _ in 0..n.unsigned_abs() {
                                self.write(seq.to_vec());
                            }
                        } else {
                            term.scroll_display(Scroll::Delta(n));
                        }
                    }
                }
            }
            if focused {
                let mode = *term.mode();
                let selection_text = term.selection_to_string();
                let events = if fresh {
                    ui.input(|i| i.events.clone())
                } else {
                    Vec::new()
                };
                let mut out: Vec<u8> = Vec::new();
                // the modifiers of the key that typed the text (not the ones held at the end
                // of the frame: a quick Alt+V lets go of Alt before the frame is drawn)
                let mut key_mods: Option<egui::Modifiers> = None;
                // Alt+letter pressed and its text not seen yet: Windows sometimes sends no
                // text for Alt combinations, the letter is sent from the key then
                let mut alt_letter: Option<u8> = None;
                for ev in events {
                    match ev {
                        egui::Event::Text(t) => {
                            // Alt+key → ESC + key (Meta), as terminals do: Claude Code's Alt+V
                            // pastes an image, readline's Alt+B/F move by word. Ctrl+Alt is
                            // AltGr on many layouts (@, #, [ …), so that stays plain text.
                            let m = key_mods.unwrap_or_else(|| ui.input(|i| i.modifiers));
                            if m.alt && !m.ctrl {
                                out.push(0x1b);
                            }
                            out.extend(t.as_bytes());
                            alt_letter = None;
                        }
                        egui::Event::Paste(t) => {
                            let t = t.replace("\r\n", "\r").replace('\n', "\r");
                            if mode.contains(TermMode::BRACKETED_PASTE) {
                                out.extend(b"\x1b[200~");
                                out.extend(agentdeck_core::util::paste_safe(&t).as_bytes());
                                out.extend(b"\x1b[201~");
                            } else {
                                out.extend(t.as_bytes());
                            }
                        }
                        // egui turns Ctrl+C / Ctrl+X into Copy / Cut
                        egui::Event::Copy => match &selection_text {
                            Some(s) if !s.is_empty() => {
                                ui.ctx().copy_text(s.clone());
                                self.badge = "Copied";
                                self.copied_at = Some(std::time::Instant::now());
                                term.selection = None;
                            }
                            _ => out.push(0x03),
                        },
                        egui::Event::Cut => out.push(0x18),
                        // Ctrl+V with a picture on the clipboard (no text): what Alt+V does,
                        // which is how Claude Code takes an image on Windows
                        egui::Event::PasteImage(_) => out.extend(b"\x1bv"),
                        egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } => {
                            key_mods = Some(modifiers);
                            if let Some(c) = alt_letter.take() {
                                out.extend([0x1b, c]);
                            }
                            if modifiers.alt && !modifiers.ctrl {
                                alt_letter = alt_letter_of(key, modifiers.shift);
                            }
                            if let Some(b) =
                                key_bytes(key, modifiers, mode.contains(TermMode::APP_CURSOR))
                            {
                                out.extend(b);
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(c) = alt_letter {
                    out.extend([0x1b, c]);
                }
                if !out.is_empty() {
                    term.scroll_display(Scroll::Bottom);
                    drop(term);
                    self.typed.extend_from_slice(&out);
                    self.line_dirty = !matches!(out.last(), Some(b'\r' | 0x03));
                    self.write(out);
                }
            }
        }
        if let Some(s) = self.clipboard.lock().ok().and_then(|mut c| c.take()) {
            ui.ctx().copy_text(s);
        }

        // Files dropped on the window: type their paths, as Windows Terminal does
        // (quoted when they have spaces), so agents like Claude Code can pick them up.
        // only files let go over this console (elsewhere the window imports them)
        let drop_pos: Option<egui::Pos2> =
            ui.ctx().data(|d| d.get_temp(crate::chrome::drop_pos_id()));
        let over_me = drop_pos.is_none_or(|p| rect.contains(p));
        let dropped = if fresh && over_me {
            ui.input(|i| i.raw.dropped_files.clone())
        } else {
            Vec::new()
        };
        if !dropped.is_empty() {
            ui.ctx()
                .data_mut(|d| d.insert_temp(crate::chrome::drop_taken_id(), true));
        }
        let paths: Vec<String> = dropped
            .iter()
            .map(|f| f.path())
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| {
                let s = p.display().to_string();
                if s.contains(' ') {
                    format!("\"{s}\"")
                } else {
                    s
                }
            })
            .collect();
        if !paths.is_empty() {
            let text = paths.join(" ") + " ";
            let mut out = Vec::new();
            if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
                out.extend(b"\x1b[200~");
                out.extend(agentdeck_core::util::paste_safe(&text).as_bytes());
                out.extend(b"\x1b[201~");
            } else {
                out.extend(text.as_bytes());
            }
            self.term.lock().scroll_display(Scroll::Bottom);
            self.write(out);
            resp.request_focus();
        }
        let files_hovering = over_me && ui.input(|i| !i.raw.hovered_files.is_empty());

        // ---------- paint
        self.rescan();
        // search matches on screen: (line, from column, to column, the current one)
        let marks: Vec<(i32, usize, usize, bool)> = match &self.find {
            Some(f) if f.len > 0 => {
                let off = self.term.lock().grid().display_offset() as i32;
                let (top, bottom) = (-off, lines as i32 - 1 - off);
                f.hits
                    .iter()
                    .enumerate()
                    .filter(|(_, (l, _))| (top..=bottom).contains(l))
                    .map(|(i, (l, c))| (*l, *c, c + f.len, f.current == Some(i)))
                    .collect()
            }
            _ => Vec::new(),
        };
        let painter = ui.painter_at(rect);
        let glass = crate::theme::pal().glass;
        let strength = crate::glass::hover(ui, id, resp.hovered());
        painter.rect_filled(
            rect,
            crate::theme::radius(),
            glass
                .tint(pal.bg, 1.0)
                .blend(crate::glass::wash(accent, strength))
                .gamma_multiply(crate::theme::pal().layout.terminal_opacity),
        );
        if strength > 0.0 {
            painter.add(crate::glass::surface_reflection(
                rect,
                crate::theme::radius(),
                glass.glass_reflection * 4.0 * strength,
            ));
        }
        if glass.enabled {
            painter.rect_stroke(
                rect,
                crate::theme::radius(),
                egui::Stroke::new(1.0, Color32::from_white_alpha(32)),
                egui::StrokeKind::Inside,
            );
        }
        let term = self.term.lock();
        let content = term.renderable_content();
        let display_offset = content.display_offset as i32;
        let selection = content.selection;
        let cursor = content.cursor;
        let overrides = content.colors;

        // the rows are kept between frames (made again each frame, for every console, before)
        let mut rows = std::mem::take(&mut self.rows_buf);
        rows.resize_with(lines, || Vec::with_capacity(cols));
        rows.truncate(lines);
        for r in rows.iter_mut() {
            r.clear();
        }
        // search hits on the lines shown, only (all of them were looked through for every cell)
        let marks: Vec<(i32, usize, usize, bool)> = marks
            .into_iter()
            .filter(|(l, ..)| {
                let row = *l + display_offset;
                row >= 0 && (row as usize) < lines
            })
            .collect();
        for ic in content.display_iter {
            let row = ic.point.line.0 + display_offset;
            if row < 0 || row as usize >= lines {
                continue;
            }
            let c = &ic.cell;
            let mut fg = pal.color(&c.fg, overrides, true, c.flags);
            let mut bg = pal.color(&c.bg, overrides, false, Flags::empty());
            if c.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if selection.is_some_and(|s| s.contains(ic.point)) {
                bg = pal.selection;
            }
            if let Some(m) = (!marks.is_empty())
                .then(|| {
                    marks.iter().find(|(l, a, b, _)| {
                        *l == ic.point.line.0 && (*a..*b).contains(&ic.point.column.0)
                    })
                })
                .flatten()
            {
                bg = if m.3 {
                    Color32::from_rgb(0xF9, 0x73, 0x16)
                } else {
                    Color32::from_rgb(0xEA, 0xB3, 0x08)
                };
                fg = Color32::from_rgb(0x11, 0x11, 0x11);
            }
            if c.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            let ch = if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                '\u{0}'
            } else {
                c.c
            };
            rows[row as usize].push((ch, fg, bg, c.flags));
        }
        // a cell's left edge, on whole pixels so neighbours touch (no seams between them)
        let px = ui.ctx().pixels_per_point();
        let snap = |v: f32| (v * px).round() / px;
        let cell_x = |ci: usize| snap(inner.left() + ci as f32 * cell.x);
        for (r, row) in rows.iter().enumerate() {
            let y0 = snap(inner.top() + r as f32 * cell.y);
            let y1 = snap(inner.top() + (r + 1) as f32 * cell.y);
            // backgrounds: one rectangle per run of the same colour
            let mut ci = 0;
            while ci < row.len() {
                let bg = row[ci].2;
                let start = ci;
                while ci < row.len() && row[ci].2 == bg {
                    ci += 1;
                }
                if bg != pal.bg {
                    painter.rect_filled(
                        Rect::from_min_max(
                            egui::pos2(cell_x(start), y0),
                            egui::pos2(cell_x(ci), y1),
                        ),
                        0.0,
                        bg,
                    );
                }
            }
            // text: runs anchored to their first cell, so a glyph that isn't one cell wide
            // can't push the rest of the line out of place; such glyphs (and wide ones) are
            // drawn alone in their cells, and block elements (the Claude logo) as shapes
            let mut job = LayoutJob::default();
            let mut run = String::new();
            let mut run_fmt: Option<TextFormat> = None;
            let mut run_start = 0usize;
            let flush = |job: &mut LayoutJob,
                         run: &mut String,
                         run_fmt: &mut Option<TextFormat>,
                         start: usize| {
                if let Some(f) = run_fmt.take() {
                    if !run.trim().is_empty() || f.underline != egui::Stroke::NONE {
                        job.append(&std::mem::take(run), 0.0, f);
                        let galley = ui.ctx().fonts_mut(|fo| fo.layout_job(std::mem::take(job)));
                        painter.galley(egui::pos2(cell_x(start), y0), galley, pal.fg);
                    }
                    run.clear();
                }
            };
            for (ci, (ch, fg, _, flags)) in row.iter().enumerate() {
                let fmt = TextFormat {
                    font_id: font.clone(),
                    color: *fg,
                    italics: flags.contains(Flags::ITALIC),
                    underline: if flags.intersects(Flags::ALL_UNDERLINES) {
                        egui::Stroke::new(1.0, *fg)
                    } else {
                        egui::Stroke::NONE
                    },
                    strikethrough: if flags.contains(Flags::STRIKEOUT) {
                        egui::Stroke::new(1.0, *fg)
                    } else {
                        egui::Stroke::NONE
                    },
                    ..Default::default()
                };
                if *ch == '\u{0}' {
                    // the second half of a wide character: nothing of its own
                    flush(&mut job, &mut run, &mut run_fmt, run_start);
                    continue;
                }
                let c = if *ch == '\t' { ' ' } else { *ch };
                let cell_rect =
                    Rect::from_min_max(egui::pos2(cell_x(ci), y0), egui::pos2(cell_x(ci + 1), y1));
                if block_element(&painter, cell_rect, c, *fg) {
                    flush(&mut job, &mut run, &mut run_fmt, run_start);
                    continue;
                }
                let wide = flags.contains(Flags::WIDE_CHAR);
                if wide || !fits_cell(ui.ctx(), &font, c, cell.x) {
                    // alone, centred in its cell (two for a wide one)
                    flush(&mut job, &mut run, &mut run_fmt, run_start);
                    let w = if wide { 2.0 * cell.x } else { cell.x };
                    let g = ui.ctx().fonts_mut(|fo| {
                        fo.layout_job(LayoutJob::single_section(c.to_string(), fmt.clone()))
                    });
                    let x = cell_x(ci) + (w - g.size().x) / 2.0;
                    painter.galley(egui::pos2(x, y0), g, pal.fg);
                    continue;
                }
                if run_fmt.as_ref() != Some(&fmt) {
                    flush(&mut job, &mut run, &mut run_fmt, run_start);
                    run_fmt = Some(fmt);
                    run_start = ci;
                } else if run.is_empty() {
                    run_start = ci;
                }
                run.push(c);
            }
            flush(&mut job, &mut run, &mut run_fmt, run_start);
        }
        self.rows_buf = rows;
        // cursor
        let cur_row = cursor.point.line.0 + display_offset;
        if cursor.shape != CursorShape::Hidden && (0..lines as i32).contains(&cur_row) {
            let x = inner.left() + cursor.point.column.0 as f32 * cell.x;
            let y = inner.top() + cur_row as f32 * cell.y;
            let r = Rect::from_min_size(egui::pos2(x, y), cell);
            let _ = match (focused, cursor.shape) {
                (true, CursorShape::Beam) => painter.rect_filled(
                    Rect::from_min_size(r.min, Vec2::new(2.0, cell.y)),
                    0.0,
                    pal.cursor,
                ),
                (true, CursorShape::Underline) => painter.rect_filled(
                    Rect::from_min_size(
                        egui::pos2(r.left(), r.bottom() - 2.0),
                        Vec2::new(cell.x, 2.0),
                    ),
                    0.0,
                    pal.cursor,
                ),
                (true, _) => painter.rect_filled(r, 1.0, pal.cursor.gamma_multiply(0.7)),
                (false, _) => painter.rect_stroke(
                    r,
                    1.0,
                    egui::Stroke::new(1.0, pal.cursor),
                    egui::StrokeKind::Inside,
                ),
            };
        }
        // the link under Ctrl + pointer, underlined
        if let Some((cells, _)) = &link {
            for p in cells {
                let row = p.line.0 + display_offset;
                if (0..lines as i32).contains(&row) {
                    let x = inner.left() + p.column.0 as f32 * cell.x;
                    let y = inner.top() + (row + 1) as f32 * cell.y - 1.0;
                    painter.line_segment(
                        [egui::pos2(x, y), egui::pos2(x + cell.x, y)],
                        egui::Stroke::new(1.0, accent),
                    );
                }
            }
        }
        // scrollbar on the right: thumb = what's on screen within the whole history
        let history = term.grid().history_size();
        let offset = content.display_offset;
        drop(term);
        if history > 0 {
            let track = egui::Rect::from_min_max(
                egui::pos2(rect.right() - pad - bar_w + 2.0, rect.top() + pad),
                egui::pos2(rect.right() - pad, rect.bottom() - pad),
            );
            let total = (history + lines) as f32;
            let thumb_h = (track.height() * lines as f32 / total).max(24.0);
            let top_frac = (history - offset) as f32 / total; // 0 = oldest at top
            let thumb_top = track.top()
                + (track.height() - thumb_h)
                    * (top_frac / (1.0 - lines as f32 / total).max(0.0001)).clamp(0.0, 1.0);
            let thumb = egui::Rect::from_min_size(
                egui::pos2(track.left(), thumb_top),
                egui::vec2(track.width(), thumb_h),
            );
            let bar = ui.interact(track, resp.id.with("scrollbar"), Sense::click_and_drag());
            let active = bar.hovered() || bar.dragged() || offset > 0;
            if active {
                painter.rect_filled(track, 4.0, pal.fg.gamma_multiply(0.06));
            }
            painter.rect_filled(
                thumb.shrink2(egui::vec2(1.0, 0.0)),
                4.0,
                pal.fg.gamma_multiply(if bar.dragged() {
                    0.55
                } else if active {
                    0.35
                } else {
                    0.18
                }),
            );
            if let Some(p) = bar.interact_pointer_pos() {
                if bar.dragged() || bar.clicked() {
                    // pointer position → how far back in history (thumb centered on the pointer)
                    let frac = ((p.y - track.top() - thumb_h / 2.0)
                        / (track.height() - thumb_h).max(1.0))
                    .clamp(0.0, 1.0);
                    let want = ((1.0 - frac) * history as f32).round() as i32;
                    let mut t = self.term.lock();
                    let cur = t.grid().display_offset() as i32;
                    t.scroll_display(Scroll::Delta(want - cur));
                }
            }
            if bar.hovered() || bar.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
        }
        // colored frame: the pane's color, strong when it has the keyboard (users like it)
        // a file dragged over the window lights it up: drop it to type its path
        let border = if focused || files_hovering {
            accent
        } else {
            accent.gamma_multiply(0.35)
        };
        painter.rect_stroke(
            rect.shrink(0.5),
            crate::theme::radius(),
            egui::Stroke::new(if focused || files_hovering { 3.0 } else { 2.5 }, border),
            egui::StrokeKind::Inside,
        );
        // "Copied" badge for a moment after copying
        if let Some(at) = self.copied_at {
            let age = at.elapsed().as_secs_f32();
            let life = if self.badge == "Copied" { 1.2 } else { 3.5 };
            if age < life {
                let a = (life - age).min(0.3) / 0.3;
                let g = painter.layout_no_wrap(
                    self.badge.into(),
                    FontId::proportional(crate::theme::fs(12.0)),
                    Color32::WHITE.gamma_multiply(a),
                );
                let r = egui::Rect::from_min_size(
                    rect.right_bottom() + Vec2::new(-g.size().x - 34.0, -g.size().y - 22.0),
                    g.size() + Vec2::new(16.0, 8.0),
                );
                painter.rect_filled(r, 6.0, accent.gamma_multiply(0.9 * a));
                painter.galley(r.min + Vec2::new(8.0, 4.0), g, Color32::WHITE);
                ui.ctx().request_repaint();
            } else {
                self.copied_at = None;
            }
        }
        self.find_bar(ui, rect, resp.id, accent);
        if offset > 0 && self.find.is_none() {
            painter.text(
                rect.right_top() + Vec2::new(-10.0, 8.0),
                egui::Align2::RIGHT_TOP,
                format!("↑ {} lines", offset),
                FontId::proportional(crate::theme::fs(11.0)),
                pal.fg.gamma_multiply(0.6),
            );
        }
    }

    /// The find bar, at the console's top right.
    fn find_bar(&mut self, ui: &mut egui::Ui, rect: Rect, id: egui::Id, accent: Color32) {
        let Some(f) = self.find.as_mut() else {
            return;
        };
        // room for "No results" between the field and the buttons
        let w = 400.0_f32.min(rect.width() - 24.0);
        let r = Rect::from_min_size(
            egui::pos2(rect.right() - 30.0 - w, rect.top() + 8.0),
            Vec2::new(w, 34.0),
        );
        let mut step = 0;
        let mut close = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
            egui::Frame::new()
                .fill(crate::theme::card())
                .stroke(egui::Stroke::new(1.0, accent))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let te = ui.add(
                            egui::TextEdit::singleline(&mut f.query)
                                .id(id.with("find"))
                                .hint_text("Find")
                                .desired_width((w - 230.0).max(60.0)),
                        );
                        if f.focus {
                            te.request_focus();
                            f.focus = false;
                        }
                        let (enter, shift, esc) = ui.input(|i| {
                            (
                                i.key_pressed(egui::Key::Enter),
                                i.modifiers.shift,
                                i.key_pressed(egui::Key::Escape),
                            )
                        });
                        // Enter: older match, Shift+Enter: newer (the field keeps the keyboard)
                        if te.lost_focus() && enter {
                            step = if shift { 1 } else { -1 };
                            te.request_focus();
                        }
                        if esc && (te.has_focus() || te.lost_focus()) {
                            close = true;
                        }
                        f.has_focus = te.has_focus();
                        let count = match (f.hits.len(), f.current) {
                            (0, _) if f.query.is_empty() => String::new(),
                            (0, _) => "No results".into(),
                            (n, Some(c)) => format!("{} / {n}", c + 1),
                            (n, None) => format!("{n}"),
                        };
                        ui.label(
                            egui::RichText::new(count)
                                .small()
                                .color(crate::theme::muted()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::kit::small_button(ui, "×")
                                .on_hover_text("Close (Esc)")
                                .clicked()
                            {
                                close = true;
                            }
                            if crate::kit::small_button(ui, "↓")
                                .on_hover_text("Newer (Shift+Enter)")
                                .clicked()
                            {
                                step = 1;
                            }
                            if crate::kit::small_button(ui, "↑")
                                .on_hover_text("Older (Enter)")
                                .clicked()
                            {
                                step = -1;
                            }
                            // (the count would touch the button otherwise)
                            ui.add_space(6.0);
                        });
                    });
                });
        });
        if close {
            self.find = None;
            self.want_focus = true;
        } else if step != 0 {
            self.step_find(step);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        match &self.out {
            Out::Local(w) => {
                let _ = w.send(Msg::Shutdown);
            }
            // the console keeps running in the host; only this window stops listening
            Out::Hosted(c) => c.detach(),
        }
    }
}

// ---------------------------------------------------------------- colors

struct Palette {
    ansi: [Color32; 16],
    fg: Color32,
    bg: Color32,
    cursor: Color32,
    selection: Color32,
}

fn hex(s: &str) -> Color32 {
    crate::theme::hex(Some(s)).unwrap_or(Color32::GRAY)
}

impl Palette {
    fn new(t: &TerminalColors) -> Palette {
        Palette {
            ansi: [
                hex(&t.black),
                hex(&t.red),
                hex(&t.green),
                hex(&t.yellow),
                hex(&t.blue),
                hex(&t.magenta),
                hex(&t.cyan),
                hex(&t.white),
                hex(&t.bright_black),
                hex(&t.bright_red),
                hex(&t.bright_green),
                hex(&t.bright_yellow),
                hex(&t.bright_blue),
                hex(&t.bright_magenta),
                hex(&t.bright_cyan),
                hex(&t.bright_white),
            ],
            fg: hex(&t.foreground),
            bg: hex(&t.background),
            cursor: hex(&t.cursor),
            selection: hex(&t.cursor).gamma_multiply(0.35),
        }
    }

    fn rgb(c: Rgb) -> Color32 {
        Color32::from_rgb(c.r, c.g, c.b)
    }

    fn indexed(&self, i: u8) -> Color32 {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                let i = i - 16;
                let v = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
                Color32::from_rgb(v(i / 36), v((i / 6) % 6), v(i % 6))
            }
            _ => {
                let g = 8 + (i - 232) * 10;
                Color32::from_rgb(g, g, g)
            }
        }
    }

    fn color(
        &self,
        c: &AColor,
        overrides: &alacritty_terminal::term::color::Colors,
        fg: bool,
        flags: Flags,
    ) -> Color32 {
        match c {
            AColor::Spec(rgb) => Self::rgb(*rgb),
            AColor::Indexed(i) => {
                let i = if fg && flags.contains(Flags::BOLD) && *i < 8 {
                    i + 8
                } else {
                    *i
                };
                overrides[i as usize]
                    .map(Self::rgb)
                    .unwrap_or_else(|| self.indexed(i))
            }
            AColor::Named(n) => {
                if let Some(o) = overrides[*n] {
                    return Self::rgb(o);
                }
                let idx = *n as usize;
                match n {
                    NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
                    NamedColor::Background => self.bg,
                    NamedColor::Cursor => self.cursor,
                    NamedColor::DimForeground => self.fg.gamma_multiply(0.7),
                    _ if idx < 16 => {
                        let i = if fg && flags.contains(Flags::BOLD) && idx < 8 {
                            idx + 8
                        } else {
                            idx
                        };
                        self.ansi[i]
                    }
                    _ if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                        .contains(&idx) =>
                    {
                        self.ansi[idx - NamedColor::DimBlack as usize].gamma_multiply(0.7)
                    }
                    _ => {
                        if fg {
                            self.fg
                        } else {
                            self.bg
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- mouse

/// The letter of an Alt+letter key (ESC + it is what programs expect).
fn alt_letter_of(key: egui::Key, shift: bool) -> Option<u8> {
    let n = key.name();
    let c = n
        .chars()
        .next()
        .filter(|c| n.len() == 1 && c.is_ascii_alphabetic())?;
    Some(if shift {
        c.to_ascii_uppercase()
    } else {
        c.to_ascii_lowercase()
    } as u8)
}

/// Modifier bits of a mouse report: shift 4, alt 8, ctrl 16.
fn mods(m: egui::Modifiers) -> u8 {
    (if m.shift { 4 } else { 0 }) + (if m.alt { 8 } else { 0 }) + (if m.ctrl { 16 } else { 0 })
}

/// A mouse report in the encoding the program asked for (SGR, else the classic X10 one).
/// `col`/`row` are 1-based.
fn mouse_seq(mode: TermMode, button: u8, col: usize, row: usize, release: bool) -> Vec<u8> {
    if mode.contains(TermMode::SGR_MOUSE) {
        format!(
            "\x1b[<{button};{col};{row}{}",
            if release { 'm' } else { 'M' }
        )
        .into_bytes()
    } else {
        // classic: a release is button 3 (keeping modifier bits), coordinates offset by 32
        let b = if release {
            3 | (button & !3 & !32)
        } else {
            button
        };
        vec![
            0x1b,
            b'[',
            b'M',
            32 + b,
            (32 + col.min(223)) as u8,
            (32 + row.min(223)) as u8,
        ]
    }
}

// ---------------------------------------------------------------- keys

/// Bytes for keys that don't arrive as text (arrows, Enter, Ctrl+letter…).
fn key_bytes(key: egui::Key, m: egui::Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    use egui::Key as K;
    let mod_param = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.ctrl as u8);
    let arrow = |c: char| {
        if mod_param > 1 {
            Some(format!("\x1b[1;{mod_param}{c}").into_bytes())
        } else if app_cursor {
            Some(format!("\x1bO{c}").into_bytes())
        } else {
            Some(format!("\x1b[{c}").into_bytes())
        }
    };
    let tilde = |n: u8| {
        if mod_param > 1 {
            Some(format!("\x1b[{n};{mod_param}~").into_bytes())
        } else {
            Some(format!("\x1b[{n}~").into_bytes())
        }
    };
    match key {
        K::Enter => Some(if m.alt {
            b"\x1b\r".to_vec()
        } else {
            b"\r".to_vec()
        }),
        K::Backspace => Some(if m.ctrl {
            vec![0x08]
        } else if m.alt {
            b"\x1b\x7f".to_vec()
        } else {
            vec![0x7f]
        }),
        K::Tab => Some(if m.shift {
            b"\x1b[Z".to_vec()
        } else {
            b"\t".to_vec()
        }),
        K::Escape => Some(vec![0x1b]),
        K::ArrowUp => arrow('A'),
        K::ArrowDown => arrow('B'),
        K::ArrowRight => arrow('C'),
        K::ArrowLeft => arrow('D'),
        K::Home => arrow('H'),
        K::End => arrow('F'),
        K::Insert => tilde(2),
        K::Delete => tilde(3),
        K::PageUp => tilde(5),
        K::PageDown => tilde(6),
        K::F1 => Some(b"\x1bOP".to_vec()),
        K::F2 => Some(b"\x1bOQ".to_vec()),
        K::F3 => Some(b"\x1bOR".to_vec()),
        K::F4 => Some(b"\x1bOS".to_vec()),
        K::F5 => tilde(15),
        K::F6 => tilde(17),
        K::F7 => tilde(18),
        K::F8 => tilde(19),
        K::F9 => tilde(20),
        K::F10 => tilde(21),
        K::F11 => tilde(23),
        K::F12 => tilde(24),
        _ if m.ctrl && !m.alt => {
            // Ctrl+letter → control code (Ctrl+C/X/V come as Copy/Cut/Paste events)
            let name = key.name();
            let ch = name.chars().next()?;
            if name.len() == 1 && ch.is_ascii_alphabetic() {
                Some(vec![(ch.to_ascii_uppercase() as u8) & 0x1f])
            } else {
                match key {
                    K::OpenBracket => Some(vec![0x1b]),
                    K::Backslash => Some(vec![0x1c]),
                    K::CloseBracket => Some(vec![0x1d]),
                    K::Space => Some(vec![0x00]),
                    _ => None,
                }
            }
        }
        // Alt+letter arrives as text and gets its ESC prefix there (sending it here too
        // made Alt+V reach programs twice)
        _ => None,
    }
}

/// A grid's text, scrollback included (wrapped lines joined, trailing blanks trimmed).
pub fn grid_text(grid: &Grid<Cell>) -> String {
    let cols = grid.columns();
    let mut out = String::new();
    let mut line = String::new();
    for l in -(grid.history_size() as i32)..grid.screen_lines() as i32 {
        let row = &grid[Line(l)];
        for c in 0..cols {
            let cell = &row[Column(c)];
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                line.push(if cell.c == '\t' { ' ' } else { cell.c });
            }
        }
        if !row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
            out.push_str(line.trim_end());
            out.push('\n');
            line.clear();
        }
    }
    out.push_str(line.trim_end());
    out.trim_end().to_string() + "\n"
}

/// A console's screen kept up to date as its output comes in (in the background host, for the
/// phone page): reading it is cheap, instead of replaying all the output each time.
pub struct LiveScreen {
    term: Term<alacritty_terminal::event::VoidListener>,
    parser: alacritty_terminal::vte::ansi::Processor,
    pub size: (u16, u16),
}

impl LiveScreen {
    /// A `cols`×`rows` screen that has shown `bytes`.
    pub fn new(bytes: &[u8], cols: u16, rows: u16) -> LiveScreen {
        let config = Config {
            scrolling_history: 2_000,
            ..Config::default()
        };
        let term = Term::new(
            config,
            &TermSize::new(usize::from(cols.max(10)), usize::from(rows.max(3))),
            alacritty_terminal::event::VoidListener,
        );
        let mut s = LiveScreen {
            term,
            parser: alacritty_terminal::vte::ansi::Processor::new(),
            size: (cols, rows),
        };
        s.feed(bytes);
        s
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    /// The last `lines` lines as text, and where the cursor is in them (line, column), if it
    /// shows. A program that hides the cursor and draws its own (Claude Code: one cell in
    /// reverse video) gets that cell as its cursor.
    pub fn tail(&self, lines: usize) -> (String, Option<(usize, usize)>) {
        let grid = self.term.grid();
        let shown = self.term.mode().contains(TermMode::SHOW_CURSOR);
        let cursor = if shown {
            let p = grid.cursor.point;
            Some((p.line.0, p.column.0))
        } else {
            drawn_cursor(grid)
        };
        grid_tail(grid, lines, cursor)
    }

    /// Like [`LiveScreen::tail`], with each line's colors and styles too: per line, runs of
    /// `[text, fg, bg, flags]` (colors as `#rrggbb`, "" for the default; flags: 1 bold, 2 dim,
    /// 4 italic, 8 underline). The runs of a line add up to its text.
    pub fn styled_tail(
        &self,
        lines: usize,
    ) -> (String, Option<(usize, usize)>, Vec<Vec<serde_json::Value>>) {
        let (text, cursor) = self.tail(lines);
        let grid = self.term.grid();
        let pal = Palette::new(&TerminalColors::default());
        let overrides = self.term.colors();
        let cols = grid.columns();
        let screen = grid.screen_lines() as i32;
        let first = (screen - lines as i32).max(-(grid.history_size() as i32));
        let hexs = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        let mut out: Vec<Vec<serde_json::Value>> = Vec::new();
        // the runs of the line being joined: (text, fg, bg, flags)
        let mut runs: Vec<(String, String, String, u8)> = Vec::new();
        let finish = |runs: &mut Vec<(String, String, String, u8)>| -> Vec<serde_json::Value> {
            // trailing blanks go, as in the text (only where nothing shows: no background)
            while let Some(last) = runs.last_mut() {
                if !last.2.is_empty() {
                    break;
                }
                let t = last.0.trim_end().to_string();
                if t.is_empty() {
                    runs.pop();
                } else {
                    last.0 = t;
                    break;
                }
            }
            runs.drain(..)
                .map(|(t, f, b, fl)| serde_json::json!([t, f, b, fl]))
                .collect()
        };
        for l in first..screen {
            let row = &grid[Line(l)];
            for c in 0..cols {
                let cell = &row[Column(c)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let mut fg = pal.color(&cell.fg, overrides, true, cell.flags);
                let mut bg = pal.color(&cell.bg, overrides, false, cell.flags);
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let f = if fg == pal.fg {
                    String::new()
                } else {
                    hexs(fg)
                };
                let b = if bg == pal.bg {
                    String::new()
                } else {
                    hexs(bg)
                };
                let mut fl = 0u8;
                if cell.flags.contains(Flags::BOLD) {
                    fl |= 1;
                }
                if cell.flags.contains(Flags::DIM) {
                    fl |= 2;
                }
                if cell.flags.contains(Flags::ITALIC) {
                    fl |= 4;
                }
                if cell.flags.intersects(Flags::ALL_UNDERLINES) {
                    fl |= 8;
                }
                let ch = if cell.c == '\t' { ' ' } else { cell.c };
                match runs.last_mut() {
                    Some(r) if r.1 == f && r.2 == b && r.3 == fl => r.0.push(ch),
                    _ => runs.push((ch.to_string(), f, b, fl)),
                }
            }
            if !row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
                out.push(finish(&mut runs));
            }
        }
        if !runs.is_empty() {
            out.push(finish(&mut runs));
        }
        // as many lines as the text has (its blank lines at the end were dropped)
        out.truncate(text.lines().count());
        (text, cursor, out)
    }
}

/// A cursor a program draws itself: the lowest single cell in reverse video on the screen.
fn drawn_cursor(grid: &Grid<Cell>) -> Option<(i32, usize)> {
    let cols = grid.columns();
    for l in (0..grid.screen_lines() as i32).rev() {
        let row = &grid[Line(l)];
        let mut c = 0;
        while c < cols {
            if row[Column(c)].flags.contains(Flags::INVERSE) {
                let start = c;
                while c < cols && row[Column(c)].flags.contains(Flags::INVERSE) {
                    c += 1;
                }
                if c - start == 1 {
                    return Some((l, start));
                }
            } else {
                c += 1;
            }
        }
    }
    None
}

/// Like [`grid_text`], only the last `lines` lines, and where `cursor` (screen line, column)
/// lands in them: (line index in the text, column in that line). Wrapped rows join into one
/// line, so the column counts from the start of the joined line.
pub fn grid_tail(
    grid: &Grid<Cell>,
    lines: usize,
    cursor: Option<(i32, usize)>,
) -> (String, Option<(usize, usize)>) {
    let cols = grid.columns();
    let screen = grid.screen_lines() as i32;
    let first = (screen - lines as i32).max(-(grid.history_size() as i32));
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut at: Option<(usize, usize)> = None;
    for l in first..screen {
        let row = &grid[Line(l)];
        for c in 0..cols {
            let cell = &row[Column(c)];
            if cursor == Some((l, c)) {
                at = Some((out.len(), line.chars().count()));
            }
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                line.push(if cell.c == '\t' { ' ' } else { cell.c });
            }
        }
        if !row[Column(cols - 1)].flags.contains(Flags::WRAPLINE) {
            out.push(line.trim_end().to_string());
            line.clear();
        }
    }
    if !line.is_empty() {
        out.push(line.trim_end().to_string());
    }
    // blank lines at the end go, except up to the cursor's
    let keep = at.map(|(l, _)| l + 1).unwrap_or(0);
    while out.len() > keep && out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let mut text = out.join("\n");
    text.push('\n');
    (text, at)
}

/// What `bytes` (a program's raw output) shows on a `cols`×`rows` terminal, as text.
pub fn render_text(bytes: &[u8], cols: usize, rows: usize) -> String {
    let config = Config {
        scrolling_history: 10_000,
        ..Config::default()
    };
    let mut term = Term::new(
        config,
        &TermSize::new(cols.max(10), rows.max(3)),
        alacritty_terminal::event::VoidListener,
    );
    let mut parser: alacritty_terminal::vte::ansi::Processor =
        alacritty_terminal::vte::ansi::Processor::new();
    parser.advance(&mut term, bytes);
    grid_text(term.grid())
}

/// Does this character's glyph take exactly one cell (so it can be drawn in a run of text)?
/// Remembered per character and size: asking the font each frame would cost.
fn fits_cell(ctx: &egui::Context, font: &FontId, c: char, cell_w: f32) -> bool {
    if c.is_ascii() {
        return true;
    }
    thread_local! {
        static FITS: std::cell::RefCell<std::collections::HashMap<(char, u32), bool>> =
            Default::default();
    }
    let key = (c, font.size.to_bits());
    if let Some(v) = FITS.with(|m| m.borrow().get(&key).copied()) {
        return v;
    }
    let w = ctx.fonts_mut(|f| f.glyph_width(font, c));
    let v = (w - cell_w).abs() < 0.25;
    FITS.with(|m| m.borrow_mut().insert(key, v));
    v
}

/// Block elements (U+2580..U+259F: halves, eighths, quadrants, shades) drawn as rectangles that
/// fill the cell exactly, as terminals do: a font draws them shorter than the line, which broke
/// shapes made of them (the Claude logo). False for any other character.
fn block_element(p: &egui::Painter, r: Rect, c: char, color: Color32) -> bool {
    let (x0, x1, y0, y1) = (r.left(), r.right(), r.top(), r.bottom());
    let (w, h) = (x1 - x0, y1 - y0);
    let px = p.ctx().pixels_per_point();
    let sn = |v: f32| (v * px).round() / px;
    let (xm, ym) = (sn(x0 + w / 2.0), sn(y0 + h / 2.0));
    let fill = |a: egui::Pos2, b: egui::Pos2| {
        p.rect_filled(Rect::from_min_max(a, b), 0.0, color);
    };
    let q = |ul: bool, ur: bool, ll: bool, lr: bool| {
        if ul {
            fill(egui::pos2(x0, y0), egui::pos2(xm, ym));
        }
        if ur {
            fill(egui::pos2(xm, y0), egui::pos2(x1, ym));
        }
        if ll {
            fill(egui::pos2(x0, ym), egui::pos2(xm, y1));
        }
        if lr {
            fill(egui::pos2(xm, ym), egui::pos2(x1, y1));
        }
    };
    match c {
        '\u{2580}' => fill(egui::pos2(x0, y0), egui::pos2(x1, ym)),
        '\u{2581}'..='\u{2587}' => {
            let eighths = (c as u32 - 0x2580) as f32;
            fill(
                egui::pos2(x0, sn(y1 - h * eighths / 8.0)),
                egui::pos2(x1, y1),
            );
        }
        '\u{2588}' => fill(egui::pos2(x0, y0), egui::pos2(x1, y1)),
        '\u{2589}'..='\u{258F}' => {
            let eighths = (0x2590 - c as u32) as f32;
            fill(
                egui::pos2(x0, y0),
                egui::pos2(sn(x0 + w * eighths / 8.0), y1),
            );
        }
        '\u{2590}' => fill(egui::pos2(xm, y0), egui::pos2(x1, y1)),
        '\u{2591}' | '\u{2592}' | '\u{2593}' => {
            let a = match c {
                '\u{2591}' => 0.25,
                '\u{2592}' => 0.5,
                _ => 0.75,
            };
            p.rect_filled(r, 0.0, color.gamma_multiply(a));
        }
        '\u{2594}' => fill(egui::pos2(x0, y0), egui::pos2(x1, sn(y0 + h / 8.0))),
        '\u{2595}' => fill(egui::pos2(sn(x1 - w / 8.0), y0), egui::pos2(x1, y1)),
        '\u{2596}' => q(false, false, true, false),
        '\u{2597}' => q(false, false, false, true),
        '\u{2598}' => q(true, false, false, false),
        '\u{2599}' => q(true, false, true, true),
        '\u{259A}' => q(true, false, false, true),
        '\u{259B}' => q(true, true, true, false),
        '\u{259C}' => q(true, true, false, true),
        '\u{259D}' => q(false, true, false, false),
        '\u{259E}' => q(false, true, true, false),
        '\u{259F}' => q(false, true, true, true),
        _ => return box_line(p, r, c, color),
    }
    true
}

/// Box-drawing lines (light, heavy and rounded corners: ─ │ ┌ ╭ ├ ┼ ━ ┃…) drawn from the
/// cell's middle to its edges, so neighbours join into one line as in a terminal; the font's
/// own glyphs left gaps (Claude Code's input box is made of them). False for other characters.
fn box_line(p: &egui::Painter, r: Rect, c: char, color: Color32) -> bool {
    // (up, down, left, right, heavy, rounded)
    let (u, d, l, rt, heavy, round) = match c {
        '─' => (false, false, true, true, false, false),
        '│' => (true, true, false, false, false, false),
        '┌' => (false, true, false, true, false, false),
        '┐' => (false, true, true, false, false, false),
        '└' => (true, false, false, true, false, false),
        '┘' => (true, false, true, false, false, false),
        '├' => (true, true, false, true, false, false),
        '┤' => (true, true, true, false, false, false),
        '┬' => (false, true, true, true, false, false),
        '┴' => (true, false, true, true, false, false),
        '┼' => (true, true, true, true, false, false),
        '╭' => (false, true, false, true, false, true),
        '╮' => (false, true, true, false, false, true),
        '╰' => (true, false, false, true, false, true),
        '╯' => (true, false, true, false, false, true),
        '╴' => (false, false, true, false, false, false),
        '╵' => (true, false, false, false, false, false),
        '╶' => (false, false, false, true, false, false),
        '╷' => (false, true, false, false, false, false),
        '━' => (false, false, true, true, true, false),
        '┃' => (true, true, false, false, true, false),
        '┏' => (false, true, false, true, true, false),
        '┓' => (false, true, true, false, true, false),
        '┗' => (true, false, false, true, true, false),
        '┛' => (true, false, true, false, true, false),
        '┣' => (true, true, false, true, true, false),
        '┫' => (true, true, true, false, true, false),
        '┳' => (false, true, true, true, true, false),
        '┻' => (true, false, true, true, true, false),
        '╋' => (true, true, true, true, true, false),
        _ => return false,
    };
    // on the screen's pixels (a point can be more than one), so the line is sharp
    let px = p.ctx().pixels_per_point();
    let sn = |v: f32| (v * px).round() / px;
    // the thickness from the row's height, the same in every cell: from each cell's width (cells
    // are rounded to whole pixels, so some are a pixel wider) a few columns drew a thicker,
    // shifted bit of line
    let w = sn(r.height() * if heavy { 0.1 } else { 0.05 }).max(1.0 / px);
    let cx = sn(r.center().x - w / 2.0);
    let cy = sn(r.center().y - w / 2.0);
    let fill = |x0: f32, y0: f32, x1: f32, y1: f32| {
        p.rect_filled(
            Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)),
            0.0,
            color,
        );
    };
    if round {
        // a quarter circle from the middle of one edge to the middle of the other
        let rad = (r.width() / 2.0).min(r.height() / 2.0);
        let (mx, my) = (cx + w / 2.0, cy + w / 2.0);
        let (ox, oy) = (
            if rt { mx + rad } else { mx - rad },
            if d { my + rad } else { my - rad },
        );
        let pts: Vec<egui::Pos2> = (0..=8)
            .map(|i| {
                let t = i as f32 / 8.0 * std::f32::consts::FRAC_PI_2;
                let (sx, sy) = (if rt { -1.0 } else { 1.0 }, if d { -1.0 } else { 1.0 });
                egui::pos2(ox + sx * rad * t.cos(), oy + sy * rad * t.sin())
            })
            .collect();
        p.add(egui::Shape::line(pts, egui::Stroke::new(w, color)));
        // the straight bits past the arc, to the cell's edges
        if rt {
            fill(ox, cy, r.right(), cy + w);
        } else {
            fill(r.left(), cy, ox, cy + w);
        }
        if d {
            fill(cx, oy, cx + w, r.bottom());
        } else {
            fill(cx, r.top(), cx + w, oy);
        }
        return true;
    }
    if l {
        fill(r.left(), cy, cx + w, cy + w);
    }
    if rt {
        fill(cx, cy, r.right(), cy + w);
    }
    if u {
        fill(cx, r.top(), cx + w, cy + w);
    }
    if d {
        fill(cx, cy, cx + w, r.bottom());
    }
    true
}

fn last_console() -> egui::Id {
    egui::Id::unique("last-console-with-keyboard")
}

/// Whether this console is the one that had the keyboard last.
fn had_keyboard_last(ui: &egui::Ui, me: usize) -> bool {
    ui.data(|d| d.get_temp::<usize>(last_console())) == Some(me)
}

/// No field or widget holds the keyboard, and no dialog or menu is open.
fn nobody_has_keyboard(ui: &egui::Ui) -> bool {
    ui.memory(|m| m.focused().is_none() && m.top_modal_layer().is_none())
        && !egui::Popup::is_any_open(ui.ctx())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_open_in_their_app_code_in_the_editor() {
        assert!(opens_in_its_app(Path::new(r"C:\x\shot.PNG")));
        assert!(opens_in_its_app(Path::new("report.pdf")));
        assert!(!opens_in_its_app(Path::new("src/main.rs")));
        assert!(!opens_in_its_app(Path::new("notes.md")));
        assert!(!opens_in_its_app(Path::new("Makefile")));
        // web pages and SVG are source: the editor; programs are never opened by their app
        assert!(!opens_in_its_app(Path::new("index.html")));
        assert!(!opens_in_its_app(Path::new("logo.svg")));
        assert!(!opens_in_its_app(Path::new("setup.exe")));
        assert!(runs_something(Path::new(r"C:\tmp\setup.EXE")));
        assert!(runs_something(Path::new("x.lnk")));
        assert!(!runs_something(Path::new("shot.png")));
    }

    #[test]
    fn finds_a_wrapped_path_with_spaces() {
        // as Claude Code prints it: the path wrapped by Claude itself onto an indented line
        let d = std::env::temp_dir().join(format!("agentdeck spaced {}", std::process::id()));
        let full = d.join("other sites").join("reddit pictures");
        std::fs::create_dir_all(&full).unwrap();
        let shown = full.display().to_string();
        let cut = shown.rfind(' ').unwrap();
        let text = format!(
            "paste this:\r\n\r\n  {}\r\n  {}\r\n",
            &shown[..cut],
            &shown[cut + 1..]
        );
        let s = LiveScreen::new(text.as_bytes(), 200, 10);
        let grid = s.term.grid();
        // click on the second line's word
        let p = Point::new(Line(3), Column(4));
        let (chars, _, col) = spaced_text(grid, p).expect("text around it");
        let found =
            crate::console_text::spaced_path_at(&chars, col, |x| std::path::Path::new(x).exists());
        assert_eq!(found.map(|f| f.2), Some(shown.clone()));
        // and on the first line, in a folder name with a space
        let p = Point::new(Line(2), Column(4 + shown.find("spaced").unwrap()));
        let (chars, _, col) = spaced_text(grid, p).unwrap();
        let found =
            crate::console_text::spaced_path_at(&chars, col, |x| std::path::Path::new(x).exists());
        assert_eq!(found.map(|f| f.2), Some(shown));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_a_picture_path_cut_by_the_program() {
        // as Codex prints it: the path cut mid-name onto an indented line, ")" after it
        let d = std::env::temp_dir().join(format!("agentdeck-glued-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("exec-4a054153-f144-42cb-a1fb-bb5d581b5ac1.png");
        std::fs::write(&f, b"png").unwrap();
        let shown = f.display().to_string().replace('\\', "/");
        let cut = shown.find("f144").unwrap();
        let text = format!(
            "  Download the original PNG ({}\r\n  {})\r\n\r\n  Generated image\r\n",
            &shown[..cut],
            &shown[cut..]
        );
        let s = LiveScreen::new(text.as_bytes(), 400, 10);
        let grid = s.term.grid();
        for p in [
            Point::new(Line(1), Column(6)),
            Point::new(Line(0), Column(40)),
        ] {
            let (chars, pts, col) = spaced_text(grid, p).unwrap();
            let exists = |x: &str| std::path::Path::new(x).exists();
            let plain = crate::console_text::spaced_path_at(&chars, col, exists);
            assert!(plain.is_none(), "not with the space where it was cut");
            let found = glued_variants(&chars, &pts, p)
                .into_iter()
                .find_map(|(g, _, c)| crate::console_text::spaced_path_at(&g, c, exists));
            assert_eq!(found.map(|f| f.2), Some(shown.clone()), "clicked at {p:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
    use egui::{Key, Modifiers};

    #[test]
    fn alt_letters() {
        assert_eq!(alt_letter_of(Key::V, false), Some(b'v'));
        assert_eq!(alt_letter_of(Key::B, true), Some(b'B'));
        assert_eq!(alt_letter_of(Key::Enter, false), None);
        assert_eq!(alt_letter_of(Key::Num1, false), None);
    }

    #[test]
    fn alt_letter_only_from_text() {
        // Alt+V is sent once, from the text event (ESC v); the key event adds nothing
        assert_eq!(key_bytes(Key::V, Modifiers::ALT, false), None);
    }

    #[test]
    fn keys() {
        assert_eq!(
            key_bytes(Key::Enter, Modifiers::NONE, false).unwrap(),
            b"\r"
        );
        assert_eq!(
            key_bytes(Key::ArrowUp, Modifiers::NONE, false).unwrap(),
            b"\x1b[A"
        );
        assert_eq!(
            key_bytes(Key::ArrowUp, Modifiers::NONE, true).unwrap(),
            b"\x1bOA"
        );
        assert_eq!(
            key_bytes(Key::ArrowLeft, Modifiers::CTRL, false).unwrap(),
            b"\x1b[1;5D"
        );
        assert_eq!(
            key_bytes(Key::D, Modifiers::CTRL, false).unwrap(),
            vec![0x04]
        );
        assert_eq!(
            key_bytes(Key::Delete, Modifiers::NONE, false).unwrap(),
            b"\x1b[3~"
        );
        assert_eq!(key_bytes(Key::A, Modifiers::NONE, false), None); // comes as Text
    }

    #[test]
    fn mouse_reports() {
        let sgr = TermMode::SGR_MOUSE | TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(mouse_seq(sgr, 0, 5, 3, false), b"\x1b[<0;5;3M");
        assert_eq!(mouse_seq(sgr, 0, 5, 3, true), b"\x1b[<0;5;3m");
        assert_eq!(mouse_seq(sgr, 32, 6, 3, false), b"\x1b[<32;6;3M");
        let x10 = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            mouse_seq(x10, 0, 1, 1, false),
            vec![0x1b, b'[', b'M', 32, 33, 33]
        );
        assert_eq!(
            mouse_seq(x10, 0, 1, 1, true),
            vec![0x1b, b'[', b'M', 35, 33, 33]
        );
    }

    #[test]
    fn palette_256() {
        let p = Palette::new(&TerminalColors::default());
        assert_eq!(p.indexed(16), Color32::from_rgb(0, 0, 0));
        assert_eq!(p.indexed(231), Color32::from_rgb(255, 255, 255));
        assert_eq!(p.indexed(232), Color32::from_rgb(8, 8, 8));
    }

    #[test]
    fn live_screen_gives_colored_runs() {
        let s = LiveScreen::new(
            b"plain \x1b[32mgreen\x1b[0m and \x1b[1mbold\x1b[0m\r\n\x1b[7mrev\x1b[0m",
            30,
            4,
        );
        let (text, _, runs) = s.styled_tail(100);
        assert_eq!(text, "plain green and bold\nrev\n");
        assert_eq!(runs.len(), 2);
        let first: Vec<(String, String, u64)> = runs[0]
            .iter()
            .map(|r| {
                (
                    r[0].as_str().unwrap().to_string(),
                    r[1].as_str().unwrap().to_string(),
                    r[3].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(first[0].0, "plain ");
        assert_eq!(first[1].0, "green");
        assert!(first[1].1.starts_with('#'), "green has a color");
        assert_eq!(first[2], (" and ".to_string(), String::new(), 0));
        assert_eq!((first[3].0.as_str(), first[3].2), ("bold", 1));
        // reverse video: the background gets the text color
        assert_eq!(runs[1][0][0].as_str(), Some("rev"));
        assert!(!runs[1][0][2].as_str().unwrap().is_empty());
        // the runs add up to the text
        let joined: Vec<String> = runs
            .iter()
            .map(|l| l.iter().map(|r| r[0].as_str().unwrap()).collect())
            .collect();
        assert_eq!(joined.join("\n") + "\n", text);
    }

    #[test]
    fn live_screen_keeps_up_and_finds_the_cursor() {
        let mut s = LiveScreen::new(b"hello\r\nwor", 20, 5);
        let (t, c) = s.tail(100);
        assert_eq!(t, "hello\nwor\n");
        assert_eq!(c, Some((1, 3)), "after 'wor'");
        s.feed(b"ld");
        assert_eq!(s.tail(100), ("hello\nworld\n".to_string(), Some((1, 5))));
        // hidden cursor, one cell in reverse video drawn instead (like Claude Code's prompt)
        s.feed(b"\x1b[?25l\r\n> hi\x1b[7m \x1b[27m");
        let (t, c) = s.tail(100);
        assert_eq!(t, "hello\nworld\n> hi\n");
        assert_eq!(c, Some((2, 4)));
    }
}
