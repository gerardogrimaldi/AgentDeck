# Ideas

Things that could come next, roughly grouped. Not promises; pick from here.

## Tray

- **Global hotkey** to show or hide AgentDeck from anywhere: done (Ctrl+Alt+Space, changeable in Settings).

## Consoles

- **Search the scrollback** (Ctrl+Shift+F): done.
- **Clickable links and file paths** in the console: done (Ctrl+click; files open in their default app).
- **Type into several consoles at once** (broadcast): done (right-click a tab).
- **Images in the console** (Sixel / Kitty protocols).
- **Save a console's output** to a file: done (right-click a tab).

## Agents

- **Git worktrees per agent**, so two agents don't edit the same files.
- **Current branch and changed-file count** on each space.
- **One prompt to several agents**, to compare the answers.
- **Token usage and cost** per pane, from the session files.

## Remote

- **Auto-reconnect** when an SSH connection drops.
- **Port forwarding per space** (the VPS dev server as localhost here).
- **Panes inside Docker containers** (`docker exec`).

## Windows and tabs

- **Drag a tab out** into its own window; move tabs between spaces.
- **Several windows** / a second monitor.
- **Custom keyboard shortcuts** in Settings.

## Setup and sharing

- **Space templates** (e.g. "Node project" = server + Claude + tests).
- **Share a space** as a file, secrets left out.
- **Sync the config across PCs** (a git repo or OneDrive).

## Release

- **Code signing**, so SmartScreen stops warning on install (needs a paid certificate).
- **Linux / macOS** builds (the core is portable Rust; the window and consoles are the work).
