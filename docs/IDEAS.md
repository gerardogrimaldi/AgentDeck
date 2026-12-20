# Ideas

Things that could come next, roughly grouped. Not promises; pick from here.

## Tray

- **Global hotkey** to show or hide AgentDeck from anywhere: done (Ctrl+Alt+Space, changeable in Settings).

## Consoles

- **Search the scrollback** (Ctrl+Shift+F): done.
- **Clickable links and file paths** in the console: done (Ctrl+click; files open in their default app).
- **Type into several consoles at once** (broadcast): done (right-click a tab).
- **Images in the console** (Sixel / Kitty protocols).
- **Font zoom per console**: done (Ctrl+= / Ctrl+− / Ctrl+0, Ctrl+wheel; for this run).
- **Ctrl+V pastes a picture** into Claude Code (as Alt+V does): done.
- **Open files in an editor at the line**: done (VS Code at `file:line` when installed; Settings → Consoles).
- **Save a console's output** to a file: done (right-click a tab).

## Agents

- **Git worktrees per agent**: done (tasks: New task… on a space).
- **Current branch and changed-file count** on each space: done (space header and sidebar tooltip).
- **One prompt to several agents**, to compare the answers.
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
- **Answer agents from the phone**: done (a web page AgentDeck serves on Tailscale or the local network; pair with a QR code; consoles that wait for you first, read the screen, type, Esc/Ctrl keys). Still to come: paste a screenshot, push notifications to the phone, a live stream instead of polling.
- **Come back after a reboot**: done (Claude panes resume their session; Codex panes start fresh).
- **Worktree per task**: done (nested under the space; merge, PR or discard from its menu).
- **Remote agents that outlive the connection**: SSH panes keep running on the server while the laptop sleeps, with their status in the sidebar.
- **Board view**: agents as cards in columns (needs you / working / done).
- **Status signal from any program**: done (OSC 7501 `state=working|blocked|done|idle`; blocked = needs you).
- **Attach from another terminal**: `agentdeck console attach <pane>` takes over a console in any terminal; Ctrl+\ lets go.

## Remote

- **Auto-reconnect** when an SSH connection drops.
- **Port forwarding per space** (the VPS dev server as localhost here).
- **Panes inside Docker containers**: done (Runs on → Docker; Discover lists running containers).

## Windows and tabs

- **Drag a tab out** into its own window; move tabs between spaces.
- **Several windows** / a second monitor.
- **Custom keyboard shortcuts** in Settings.
- **Move tabs with the keyboard**: done (Ctrl+Shift+PageUp / PageDown).
- **More in a tab's right-click menu**: done (Rename, Restart, Close others).

## Accounts per space

- **A git identity per space**: name, email, SSH key and GitHub account (`gh`) for everything
  run in the space, so a work space commits and pushes as one account and a personal space
  as another.
- **An agent account per space**: the Claude / Codex login (subscription) used by the
  space's agents, so one space uses one Claude or Codex account and another space another.
  Today a pane can do this with a profile (`CLAUDE_CONFIG_DIR`); this makes it the space's
  default and adds Codex (`CODEX_HOME`).

## Setup and sharing

- **Space templates** (e.g. "Node project" = server + Claude + tests).
- **Share a space** as a file, secrets left out.
- **Sync the config across PCs** (a git repo or OneDrive).

## Release

- **Code signing**, so SmartScreen stops warning on install (needs a paid certificate).
- **Linux / macOS** builds (the core is portable Rust; the window and consoles are the work).
