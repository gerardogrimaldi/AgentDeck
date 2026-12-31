# Ideas

Things that could come next, roughly grouped. Not promises; pick from here.

## Window

- **Remember the window's place and view**: done (position, size and maximized, on this PC, back to the default place when the screen is gone; also the space in front, each space's tab and the splits, put back as the consoles return).

## Tray

- **Global hotkey** to show or hide AgentDeck from anywhere: done (Ctrl+Alt+Space, changeable in Settings).

## Consoles

- **Search the scrollback** (Ctrl+Shift+F): done.
- **Clickable links and file paths** in the console: done (Ctrl+click; files open in their default app).
- **Type into several consoles at once** (broadcast): done (right-click a tab).
- **Font zoom per console**: done (Ctrl+= / Ctrl+− / Ctrl+0, Ctrl+wheel; for this run).
- **Ctrl+V pastes a picture** into Claude Code (as Alt+V does): done.
- **Open files in an editor at the line**: done (VS Code at `file:line` when installed; Settings → Consoles).
- **Save a console's output** to a file: done (right-click a tab).

## Agents

- **Git worktrees per agent**: done (tasks: New task… on a space).
- **Current branch and changed-file count** on each space: done (space header and sidebar tooltip).
- **One prompt to several agents**, to compare the answers: done ("Ask several agents…" in Ctrl+K; sends to each and splits up to four side by side).
- **Token usage and cost** per pane, from the session files: done (the bottom bar; Claude and Codex panes).
- **Bottom bar extras**: done (Codex tokens and plan use, each part on/off in Settings, tokens-only mode, CPU/memory history on hover).
- **Claude plan use** in the bar, if Claude Code ever writes it to its session files.
- **Working / done on the tab**: done (spinner while working, check when finished).
- **Notification history**: done ("Recent" at the bottom of the inbox).
- **Restore consoles after a reboot**: done (see "Come back after a reboot").

## From looking at herdr

- **Agents drive other agents**: done (`agentdeck console start | send | wait | read`, also as MCP tools).
- **Consoles keep running when AgentDeck closes**: done (they come back in their tabs).
- **Inbox**: done (top bar: needs you → working → quiet → ended; click to jump).
- **Answer agents from the phone**: done, see "Phone page" below.
- **Come back after a reboot**: done (Claude panes resume their session; Codex panes start fresh).
- **Worktree per task**: done (nested under the space; merge, PR or discard from its menu).
- **Remote agents that outlive the connection**: done (an ssh pane with *Survive drops* / `remote.persist` runs in tmux on the server and AgentDeck reattaches). Their status: done (*reconnecting* on the card, tab, bottom bar and a ring on the space).
- **Board view**: done (Ctrl+Shift+B, or the inbox button if you choose so in Settings: needs you / working / done).
- **Status signal from any program**: done (OSC 7501 `state=working|blocked|done|idle`; blocked = needs you).
- **Watch: herdr's docs (https://herdr.dev/tui/docs/, v0.9.5 when noted)**: a mouse-first terminal workspace for agents. Worth re-reading for ideas we don't have: a scripting API over a local socket, plugins with manifest actions and event hooks (a marketplace is announced), live handoff of a running session, pane history replay on restore, and saved SSH machines shown in one combined agent list.
- **Attach from another terminal**: done (`agentdeck console attach <space>/<pane>` takes over a console in the terminal you run it in; Ctrl+\ lets go; the window takes it back by itself).

## Layout packages (left over from the herdr compatibility plan)

- **Proof of compatibility**: an inventory of herdr's package calls (`tools/herdr-inventory.cjs`)
  with a test for each, side-by-side screenshots, and runs of Middle-earth, Nightglass Phone and
  an unseen package.
- **Fill the gaps**: stubbed lifecycle calls, layout and input details, cross-module dialogs.
- **Machine readings**: compare them with the system's own tools on a real SSH host, WSL distro
  and Docker container, try the failure cases, and a 30-minute mixed run.

## Remote

- **Auto-reconnect** when an SSH connection drops: done (for panes that survive drops and for port forwards, patiently, up to 30 s apart).
- **Port forwarding per space**: done (Edit space → Port forwards; `agentdeck forward add`; an `ssh -L` pane that starts with the space and reconnects).
- **Panes inside Docker containers**: done (Runs on → Docker; Discover lists running containers).

## Windows and tabs

- **A tab in its own window, and tabs between spaces**: done (right-click a tab → *Open in its own window*, *Move to space*; `agentdeck pane move`). Dragging a tab out of the window opens it there: done.
- **Several windows / a second monitor**: done as far as consoles go (each console can have its own window on any monitor); the space list and tabs stay in the main window.
- **Custom keyboard shortcuts** in Settings: done (Settings → Keyboard shortcuts; `[settings.shortcuts]`).
- **Move tabs with the keyboard**: done (Ctrl+Shift+PageUp / PageDown).
- **More in a tab's right-click menu**: done (Rename, Restart, Close others).
- ~~**A web browser tab**~~ done: WebView2 tabs (Edge engine) that agents drive over DevTools (`agentdeck browser …`, MCP `browser_*`), plus headless Edge. Servo was not used: agents need full DevTools, which only Chromium gives. Later: a *Preview* button on server panes once their address is known; Ctrl+click on a console link opening a browser tab.
- **A file viewer tab** (pending investigation, Dec 24, 2026: what AgentDeck should do with files; no editor inside for now): open a file of the space's folder in a tab (read it, maybe light edits) with syntax colors, using parts of [RSCode](https://github.com/rokartur/rscode) (VS Code rebuilt in Rust, Apache-2.0, very active). To find out first: which of its crates can be used on their own (editor view, syntax highlighting, themes) without the whole workbench, whether they draw with something that fits egui, and how much they add to the build. Fallback: a small viewer of our own with `syntect` for colors, or opening the file in RSCode/VS Code.
- **Full git in a tab**: done (Overview → View: Git: who the space acts as, changes with diffs and blame, stage/commit/branches/merge/fetch/pull/push, conflicts per block, history graph, stash; Git logins window). Next maybe: stage single lines, word-level diff colours.

## Phone page

- **The page itself**: done (served by the console host on Tailscale and/or the local network, off
  until turned on in Settings → Phone; pair with a QR code or 6 digits; consoles that wait for you
  first, read the screen, type with an own keyboard, restart a console, pull to reload).
- **Home Screen icon**: done (an iPhone copy is logged in however it is added, with a one-time
  code; the phone keeps the page for a week so the icon starts when its address is dead; Wi-Fi
  first, Tailscale as the fallback; no hanging when the network changes; a "Can't reach your PC"
  screen).
- **Paste a screenshot** from the phone into a console: done (the keys panel → *picture or screenshot…*; the PC's clipboard, then Alt+V).
- **Push notifications** to the phone: done (Web Push from the PC, encrypted per phone, only to known push services; on from the page's ⋯ menu). Next maybe: push from the background host too, so it works with the window closed.
- **A live stream** of a console instead of polling every second or so: done (`/api/stream`, a line of JSON per change; polling stays as the fallback).
- **HTTPS through Tailscale**: done (`tailscale cert` for the PC's Tailscale name, served on the same port as plain HTTP; a service worker keeps the page). Push notifications are next: they need it.
- **One address with no VPN**: done with Tailscale Funnel (off by default; no pairing there, 5 wrong tries an hour, phones idle two weeks refused, a notification per use, turns itself off, watch-only option). Next maybe: a PIN on the phone for typing over it.
- **A native iPhone app**, which could try both addresses on launch (needs an Apple developer account).

## Accounts per space

- **A git identity per space**: done (Edit space → Accounts: name, email, SSH key and GitHub
  login folder for everything run in the space).
- **An agent account per space**: done (a space's profile is the default of its panes;
  `CLAUDE_CONFIG_DIR` for Claude, `CODEX_HOME` for Codex).
- **Repos on every pane**: done (each pane card and board card shows its repo, branch and changes; files on hover). Tasks by repo: done too (a Repository choice in New task; one task per repo, shown as repo · name; merge, PR and discard in the task's own repo; a question to create a repository where there is none).
- **Accounts list, login, shown in the header and bar, repo-owner hint, per-task account**: done
  (Settings → Accounts; `agentdeck account list | add | login`; `task new --account`).

- **Git actions in the MCP**: done (git_stage, git_unstage, git_discard, git_commit, git_sync,
  git_branch, git_merge, git_stash, git_resolve, as the space's identity and login, with the Git
  view's own code; discard, push, aborting a merge and dropping a stash need confirm).

## Setup and sharing

- **Space templates**: done (New space → Start from; Node, Python, Rust, Two agents and your own in `templates\`; `agentdeck space add --template`).
- **Share a space** as a file, secrets left out: done (Edit space → Share this space…; `agentdeck space export` / `import`).
- **Sync the config across PCs**: done (`agentdeck sync use <folder>`: the config, themes and templates in a folder OneDrive or git syncs; state, logs and backups stay local).

## Release

- **Code signing**, so SmartScreen stops warning on install (needs a paid certificate).
- **Linux / macOS** builds (the core is portable Rust; the window and consoles are the work).

## Code health (from the code review, Dec 24 2026)

Found by two read-only review passes; nothing here is done yet. Done already: action codes as
enums, ui.json read once and written safely, `Config::pane_at`/`space_of`, per-console state
forgotten on close/delete/move, accessibility names on tabs and menus, the leaks of headless
Edge / the MCP CLI tool / the host's hello / temp files, the process scan and host list off the
window's thread, the Git view's per-frame copies and out-of-order diffs, usage summed once per
change, editors looked up once, ready patterns compiled once (and checked when saved), the
terminal's row buffer kept.

### Leaks and bugs

- Headless browsers record console/network only while a tool call is connected: a page that
  loads between calls (a late link, a redirect) is recorded from the next call on. Fix: one
  session that stays open per headless browser (a small watcher process) adding the recorder to
  every new page.
- Git history: a slow refresh asked for an older lanes layout can land after a newer one (the
  layout then shows until the next refresh, 15 s).

### Speed (work on the window's thread or every frame)

### Structure
- `main.rs` is split (2,250 lines left: `App`, `new`, the frame); `top_bar.rs` (1,300) and
  `space_view.rs` (1,700) could be split further (tab strip / inbox; header / cards / consoles).
- One state record per console instead of ~30 maps keyed by name (now cleaned up by hand in
  `forget_run` / `forget_pane`).
- Split `settings.rs` (`show` ~830 lines: one method per section, phone helpers apart),
  `editor.rs` (by draft type), `git_ui.rs` (changes, history, merge, stash, blame),
  `phone.rs` (pairing, http, routes), terminal `Session::ui` (input / paint), `glass` backdrop.
- A small `Job<T>` helper for the background jobs repeated by hand in git_ui, repos_ui, browser.
- `claude_color.rs` and `codex_usage.rs` share one JSONL tailer.
- One process helper in core: one `git` runner, `open_in_explorer` (copied ~7 times).
  (`CREATE_NO_WINDOW` is named now.)
- UI modules get `&Home` / `&Config` passed in instead of `Home::locate()` and reloading config.
- String fields as enums: gitview `Change.kind` (`cdp::Browser.kind` done).
- MCP tools: one blocking wrapper that also turns errors into results (replaces ~50 repeated
  `match … { Err(e) => return fail(e) }`); move config reordering into core (`Config::move_*`).
- One button API (`kit` over `glass`), a type scale and spacing constants in theme, named window
  minimums; terminal search colors from the theme.
- Smaller things: boolean-heavy parameters (`card_controls`, `chrome::tab` tuple) as structs;
  explicit imports instead of `use agentdeck_core::*`; `AgentKind::is_claude()`; core uses anyhow
  inside, strings only at the edges; ignored state-write errors logged; inline JS in `cdp.rs` in
  `.js` files; `theme::m` returning what
  egui margins take; a rustfmt check in CI.

