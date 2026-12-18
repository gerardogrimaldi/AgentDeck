# Ideas

Things that could come next, roughly grouped. Not promises; pick from here.

## Tray

- **Global hotkey** to show or hide AgentDeck from anywhere: done (Ctrl+Alt+Space, changeable in Settings).

## Consoles

- **Search the scrollback** (Ctrl+Shift+F): done.
- **Clickable links and file paths** in the console: done (Ctrl+click; files open in their default app).
- **Type into several consoles at once** (broadcast): done (right-click a tab).
- **Images in the console** (Sixel / Kitty protocols).
- **Font zoom per console**: Ctrl+scroll, Ctrl+= / Ctrl+−.
- **Open files in an editor at the line**: Ctrl+click opens VS Code at `file:line` when it's installed (a setting; the default app otherwise).
- **Save a console's output** to a file: done (right-click a tab).

## Agents

- **Git worktrees per agent**, so two agents don't edit the same files.
- **Current branch and changed-file count** on each space.
- **One prompt to several agents**, to compare the answers.
- **Token usage and cost** per pane, from the session files.
- **Working / done on the tab**: a small spinner while an agent prints, a check when it finished — see at a glance which agents are busy, without notifications.
- **Notification history**: a bell in the top bar listing the last "waiting for you" and crash messages; click one to jump to its tab.
- **Restore consoles after a reboot**: reopen the tabs that were open; Claude panes resume their last session.

## Remote

- **Auto-reconnect** when an SSH connection drops.
- **Port forwarding per space** (the VPS dev server as localhost here).
- **Panes inside Docker containers** (`docker exec`).

## Windows and tabs

- **Drag a tab out** into its own window; move tabs between spaces.
- **Several windows** / a second monitor.
- **Custom keyboard shortcuts** in Settings.
- **Move tabs with the keyboard**: Ctrl+Shift+PageUp / PageDown.
- **More in a tab's right-click menu**: Rename, Restart, Close others.

## Setup and sharing

- **Space templates** (e.g. "Node project" = server + Claude + tests).
- **Share a space** as a file, secrets left out.
- **Sync the config across PCs** (a git repo or OneDrive).

## Release

- **Code signing**, so SmartScreen stops warning on install (needs a paid certificate).
- **Linux / macOS** builds (the core is portable Rust; the window and consoles are the work).
