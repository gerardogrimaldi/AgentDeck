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
- **Images in the console** (Sixel / Kitty protocols): built on the branch `console-images`
  (decoding, placing, painting; tested against a stand-in host), not merged. Windows' own console
  layer throws the pictures away, so it needs Microsoft's newer ConPTY next to the program
  (+1.2 MB): the test and what is left are in `tools/dev/images/README.md`.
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
- **A web browser tab**: a tab that shows a web page (a dev server's localhost, docs, a PR) next to the consoles, using [Servo](https://github.com/servo/servo), the Rust web engine that can be embedded (MPL-2.0 license). To find out first: how it draws into an egui window (Servo renders with OpenGL/WebRender into its own surface; an egui texture or a child window), size of the build, Windows support. Fallback if Servo is too heavy: WebView2 (Edge, already on Windows) in a child window.
- **A file viewer tab**: open a file of the space's folder in a tab (read it, maybe light edits) with syntax colors, using parts of [RSCode](https://github.com/rokartur/rscode) (VS Code rebuilt in Rust, Apache-2.0, very active). To find out first: which of its crates can be used on their own (editor view, syntax highlighting, themes) without the whole workbench, whether they draw with something that fits egui, and how much they add to the build. Fallback: a small viewer of our own with `syntect` for colors, or opening the file in RSCode/VS Code.
- **Full git in a tab**: everything VS Code's Source Control does, for the space's repo (and each task's worktree): changed files with their diffs side by side, stage and unstage files or single lines, commit (message box, amend), push and pull with the space's git identity, branches (switch, create, merge, delete), stash, history with a graph, blame, and conflicts shown as ours/theirs with a pick per block. Today the space only shows its branch and how many files changed. To find out first: `gix` (gitoxide, pure Rust) or `git2` (libgit2) versus running `git` itself (simplest, always matches what the user's git does, uses their credential helpers); the diff view could share the file viewer's code (#23). Agents keep their own commits; this is for the user to see and steer them.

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

## Setup and sharing

- **Space templates**: done (New space → Start from; Node, Python, Rust, Two agents and your own in `templates\`; `agentdeck space add --template`).
- **Share a space** as a file, secrets left out: done (Edit space → Share this space…; `agentdeck space export` / `import`).
- **Sync the config across PCs**: done (`agentdeck sync use <folder>`: the config, themes and templates in a folder OneDrive or git syncs; state, logs and backups stay local).

## Release

- **Code signing**, so SmartScreen stops warning on install (needs a paid certificate).
- **Linux / macOS** builds (the core is portable Rust; the window and consoles are the work).
