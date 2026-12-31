# Next

Short handover for continuing work.

**Start here:** read `AGENTS.md` (rules, layout, release, testing), then this file, then
`tools/dev/README.md` (test scripts). Build: `cargo build`; test: `tools/dev/start-test.ps1`.

## Where things stand

- Released: v0.1.86 (a simpler + menu: temporary terminal and browser, your agents); v0.1.85 (delete a git branch; git file names read as written); v0.1.84 (AI accounts: named logins, switch a running agent); v0.1.83 (reopen a closed tab; consoles keep the keyboard); v0.1.82 (a shorter gear menu); v0.1.81 (bottom bar whole with a large theme; even card buttons); v0.1.80 (stopping consoles leaves another copy's alone; stop reports; Claude debug log); v0.1.79 (draggable Git divider; AI accounts list the logins panes set; buttons moved into Settings); v0.1.78 (split view dividers and a split command; a pane's icon; layout fixes); v0.1.77 (the command line and MCP do what the window does; attach works on zsh servers); v0.1.76 (saved machines and their tmux sessions; setting up agents; consoles say when they can't be used; closing a tmux console only disconnects); v0.1.75 (the space's agents, MCP servers and skills in the sidebar; glass theme everywhere); v0.1.74 (a space's GitHub sign-in is what its consoles push with); v0.1.73 (Git accounts editor; iPhone Home Screen login and keyboard spacing; window alignment); v0.1.72 (experimental Linux download, with browser tabs and the global hotkey); v0.1.71 (browser tabs drag, reorder and pop out; a dragged tab follows the pointer anywhere); v0.1.70 (agents' browser tabs temporary unless kept, and only in their own space); v0.1.69 (layout packages, machine readings, light/dark following Windows, theme artwork); v0.1.68 (roomier menus; relative paths with spaces open); v0.1.67 (closing a tab: 3 s at most, Close now); v0.1.66 (slim sidebar: running count centred over the settings gear); v0.1.65 (pictures ask where to open: tab, app, folder; text cursor and Shift+drag hint; wrapped and forward-slash paths open); v0.1.64 (Ctrl+click on a script asks: run, editor, folder; trusted folders); v0.1.63 (phone page: new look, colors in the console, Wi-Fi and Tailscale both ways with one QR code, firewall warning); v0.1.62 (Store package: virtualization off only for developer tools' AppData folders); v0.1.61 (show_image for agents; phone page security fixes; tasks and unstage can't lose work; pasted text can't run commands); v0.1.60 (browser tabs and a browser for agents; the phone page restarts itself; no leftover conhost processes; less work on the window's thread); v0.1.59 (glass panels and Christmas decorations; idle CPU from 28% to 1% with big space folders); v0.1.58 (Ctrl+click never runs programs; HTML/SVG to the editor; no freezes on escaped paths); v0.1.57 (Ctrl+click opens pictures and documents with their app; top bar badge and ? fixed); v0.1.56 (Ctrl+click on paths with spaces, also wrapped); v0.1.55 (Git actions for agents in the MCP; tokens counted without cache reads; limits say used); v0.1.54 (box lines in consoles even in every column); v0.1.53 (the Git view: changes, history graph, three-way merge, stash, logins per space; consoles drawn on the grid; agents get AgentDeck's tools and know their space); v0.1.52 (push notifications to the phone; much less CPU with consoles printing in background tabs); v0.1.50 (phone page: HTTPS over Tailscale, an internet address through Tailscale
  Funnel, live screen with cursor; bottom bar no longer flips between sessions); v0.1.49 (fewer notifications, quick close of terminals and agents, steadier
  resizes, slim sidebar alignment); v0.1.48 (plan numbers and cost back for Claude tabs kept
  running over an update); v0.1.47 (narrow-window fixes, *reconnecting* status, drag a tab out, phone live
  stream, phone picture paste).
- New work goes on a branch; release only when the owner says so.

## Next release

Nothing yet.

## The list

Everything from the first list is done except these (details in `docs/IDEAS.md`):

| # | Item | Size |
|---|------|------|
| 17 | Linux/macOS builds: Linux download since v0.1.72 (experimental); left: AppImage, updating itself, macOS download | L |
| 24 | Linux: a browser tab in a window of its own (pop-out and drag out), as on Windows | M |
| 25 | Linux: agents drive the window's browser tabs (WebKit has no DevTools; they use a headless browser) | M |
| 26 | Linux on Wayland: the global hotkey (none now; maybe the desktop's global shortcuts portal) | M |
| 27 | Linux on Wayland: web tabs without XWayland (the whole app runs through it now) | L |
| 23 | A file viewer tab: pending investigation (what AgentDeck should do with files; no editor inside for now) | ? |
| — | Code signing: skip (paid) | — |

## Plan

1. **Codex tokens**: new reader next to `usage.rs` for Codex session jsonl `token_count` events
   (`~/.codex/sessions/**`); match a pane to its newest file by cwd and start time; reuse `Summary`.
   Add GPT prices to the table or show tokens only when the model is unknown.
2. **Block toggles**: `Settings.bottom_bar` becomes a struct of bools (keep `true` → all on for old
   configs via a serde untagged/default); checkboxes in Settings → Bottom bar; `bottom_bar()` skips blocks.
3. **Plan mode**: setting `cost_display = dollars | tokens`; in tokens mode hide `$` and show
   tokens today plus context %. No guessing of plan limits.
4. **History**: `sysstats.rs` keeps a ring of the last 60 samples (2 min) per target and for the PC;
   tooltip draws a small line with `egui::Painter`.
5. **CLI restart**: when the host reports a new console id for a target that has an open tab,
   `adopt_consoles` swaps the tab's session to the new id instead of keeping the dead one.
6. **Multi-prompt**: Ctrl+K "Ask several…" → pick panes → `console::send` to each → a split view
   of their `read` outputs side by side once each `wait` returns Quiet.
7. **Board**: an Overview mode toggle; columns from the inbox classifier (`inbox_items`); cards
   reuse pane cards; drag between columns is not needed (state comes from the agent).
8. **Attach**: CLI connects to the host pipe, puts the terminal in raw mode, streams `read`
   output and forwards keystrokes through `input`; Ctrl+\ detaches; window shows "attached elsewhere".
9. **Phone**: optional tiny HTTP server in the host (off by default, bound to a chosen interface,
   token in the URL shown as a QR in Settings); pages: inbox, console text, send box, Esc/Ctrl-C keys.
   Security review before release.
10. **SSH**: wrap the remote command in `tmux new -A -s agentdeck-<pane>` when tmux exists; reconnect
    with backoff on drop; status from the reattached session.
11. **Ports**: per-space `forwards = ["3000"]` adds `-L` to the SSH pane; show them on the space header.
12. **Docker**: new `runs_on = docker` with `container`; command becomes `docker exec -it <c> <cmd>`;
    Discover lists running containers.
13. **Templates/share**: export a space to `.agentdeck-space.toml` without env/secrets and with paths
    as variables; import maps variables; templates are the same files shipped in the repo.
14. **Shortcuts**: one table of actions → default keys; `[keys]` in config overrides; Settings editor
    with conflict warning.
15. **Windows**: egui viewports; a tab moves by handing its console id to the new viewport.
17. **Linux/macOS** (in progress; details and evidence in
    [PORTING.md](PORTING.md)):
    1. Compiles and passes its tests on Linux and macOS: CI jobs on ubuntu and macos (browser
       off there); Windows-only code behind `cfg(windows)` with a plain fallback.
    2. Works there (done for Linux, checked in Docker): consoles with the login shell, the host,
       files and links with `xdg-open` / `open`, config under `~/.config/agentdeck` and
       `~/Library/Application Support/AgentDeck`, the window drawing its fonts and symbols.
    3. Tray, notifications and browser tabs per system (done for Linux, hotkey and browser tabs included).
    4. Release builds: Linux `.tar.gz` (then AppImage), macOS unsigned `.dmg`; the updater picks
       its own asset.
18. **Git identity per space** (decided with the maintainer):
    - **Settings → Accounts** holds any number of git identities: name + email (the label on
      commits) **and** how pushes prove who you are (an SSH key, or a `gh` login folder). Both
      are needed: name/email alone doesn't change which account pushes.
    - A space picks one: its panes get `GIT_AUTHOR_*`/`GIT_COMMITTER_*`,
      `GIT_SSH_COMMAND="ssh -i <key> -o IdentitiesOnly=yes"` and `GH_CONFIG_DIR`. Pane values win.
    - The space header shows it ("as work"). If the repo's remote or local config belongs to
      another account: a warning with **Fix**, which (after asking) sets the repo's local
      `user.name`/`user.email` and its remote to the right key. Only that repo changes.
19. **Agent account per space**:
    - **Settings → Accounts** also holds any number of agent accounts: Claude (`CLAUDE_CONFIG_DIR`)
      and Codex (`CODEX_HOME`) logins, each its own folder. "Add account…" makes the folder and
      opens a console to log in there (the user logs in, never AgentDeck).
    - A space picks one as the default for its agents (a pane's own profile wins). The bottom
      bar and Spending show which account a session uses.
    - **Tasks** (worktrees) use their space's accounts by default; New task… has an
      **Accounts** row ("same as space", or another git identity / agent account), saved with
      the task and shown on its tab. Use: the same repo on a second subscription.

## Working in parallel

- One agent per group; items in a group touch the same code, so don't split them:
  A = 1–5 (done), B = 6–7 (Overview/inbox),
  C = 8–9 (host and CLI), D = 10–12 (`runs_on`, SSH), E = 13–14 (config), F = 15–17, G = 18–19 (accounts).
- Claim a group: write `(taken: <branch>)` after its items in the table, in your branch.
- Own branch per agent, ideally its own worktree: `git worktree add ../agentdeck-<group> -b <branch>`.
  Each worktree has its own `target\`, so builds and `stop-test.ps1` don't clash; give each a
  different `-DevHome`.
- Keep `main.rs` edits small and local; put new code in new modules.
- Never release, push `main` or tag. When done: rebase on `main`, run the checks, and leave a
  short summary (what changed, how to test it) for the maintainer.

## Every change

`cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`; test in the scratch home
copy, never the installed app; update `docs/MANUAL.md` and `docs/IDEAS.md`; grep for personal
data before committing (public repo).
