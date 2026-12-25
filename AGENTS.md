# AgentDeck — notes for coding agents

Read this first, then `docs/PLAN.md` (scope and architecture) and `docs/IDEAS.md` (what could
come next and what is done). The user manual is `docs/MANUAL.md`; keep it true.

## Ground rules

- This repo is **public**: never commit personal configs, session ids, real paths, account
  names, keys or tokens. Personal config lives in `Documents\AgentDeck\` on the user's
  machine, outside the repo. Grep your diff for personal data before every commit.
- **Don't push, tag or release unless the maintainer asks** ("release", "deploy", yes to a
  release question). Commit on a branch; the maintainer tests first.
- The maintainer runs their own AgentDeck (installed under `%LOCALAPPDATA%\Programs\AgentDeck`)
  with live Claude sessions inside it. **Never stop, restart or update it**, never kill
  `agentdeck-app` by name: stop only processes you started, by PID or by their
  `target\…` path. Restarting their app ends their sessions.
- Don't install builds on the maintainer's machine unless asked.
- Answering a program's security question (Claude's "trust this folder?", a permission
  prompt) is the maintainer's call, not yours.
- Keep docs in sync with the code in the same commit: `README.md`, `docs/MANUAL.md`,
  `docs/CONFIG.md`, `docs/STARTUP.md`, `docs/AI-INTERFACE.md`, `docs/IDEAS.md`, and
  `crates/agentdeck-core/src/home_agents.md` (the AGENTS.md written into the user's config
  folder; it must match the CLI and MCP tools).
- Write user-facing text plainly: short sentences, no jargon, say what happens.

## Build and check

- Toolchain: Rust stable, `x86_64-pc-windows-gnu` with WinLibs MinGW on `PATH`
  (`docs/BUILDING.md`). No Visual Studio.
- Before every commit: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- `target\` gets big (several GB): `cargo clean` after a release.

## Layout

- `crates/agentdeck-core`: config model, validation, atomic save + backups (`store.rs`),
  launching and supervising panes (`launch.rs`, `supervise.rs`), live process scan
  (`live.rs`), discovery of Claude/Codex sessions and Ollama models (`discover.rs`), git
  worktree tasks (`task.rs`), the console-host protocol client (`console.rs`), the manual
  (`manual.rs`, built from `docs/MANUAL.md`), updates (`update.rs`). All config reads and
  writes go through here.
- `crates/agentdeck-cli`: the `agentdeck` command (`--json` everywhere) and the MCP server
  (`mcp.rs`). `agentdeck exec-pane <space>/<pane>` is the supervisor every console runs under.
- `crates/agentdeck-app`: the egui window.
  - `main.rs`: the `App` struct, `App::new`, the frame (`ui`, `logic`) and shared helpers. Its
    methods live in child modules by area (each `use super::*;` and `impl App`): `top_bar.rs`,
    `sidebar.rs`, `space_view.rs` (header, cards, board, consoles, pop-outs), `bottom_bar.rs`,
    `dialogs.rs`, `attention.rs` (needs-you, agents at work, Claude colors), `lifecycle.rs`
    (start/stop, adopting host consoles, the process scan), `config_ops.rs` (edits, reloads,
    forgetting gone panes), `app_state.rs` (ui.json), `tasks.rs`, `update_ui.rs`.
  - `browser_ui.rs`: browser tabs (WebView2); `webview2_loader.rs`: the loader stand-ins (GNU).
  - `terminal.rs`: one console (alacritty_terminal grid, input, links, find, zoom).
  - `host.rs`: the background console host (`agentdeck-app --host`); consoles outlive the
    window; it answers ConPTY's cursor query when no window is attached.
  - `chrome.rs`: window chrome, tabs (slide, fade, flares), icons (`Glyph`).
  - `codex_usage.rs`: tokens/context/plan use from Codex session files.
  - `usage.rs`: tokens/context/cost from Claude session files (list prices in the code;
    update them from Anthropic's pricing page when models change).
  - `sysstats.rs`: PC and per-console CPU/memory (sysinfo, background thread).
  - `claude_color.rs`: follows each Claude pane's session file (color sync, session id for
    resume, usage).
  - `help.rs`: the F1 manual panel. `osc_notify.rs`: OSC 9/777 notifications and OSC 7501
    status. `console_text.rs`: links and paths in console text.
- `crates/agentdeck-setup`: the installer. `packaging/`: MSIX and winget manifests.

## Releasing (only when asked)

0. Pick what goes in: `release-features.toml` (e.g. `browser = false` leaves browser tabs out;
   the release build reads it, CI builds both ways).
1. Bump `version` in the root `Cargo.toml` and the `agentdeck-core = { version = … }` lines
   in `crates/*/Cargo.toml` (auto-update compares versions).
2. Write `docs/releases/vX.Y.Z.md` (Highlights / Also, plain words): it is the GitHub release
   text and the in-app "What's new".
3. Commit "Release vX.Y.Z", fast-forward `main`, push, then tag `vX.Y.Z` and push the tag.
   `.github/workflows/release.yml` builds the installer, zip and SHA-256 files.
4. The build takes several minutes: don't wait on it. Hand the watch to a background agent (or
   `gh run watch` with `run_in_background`) that reports when the run ends and whether
   `gh release view vX.Y.Z` has six assets, and keep working on the next task meanwhile
   (the site manual, README, notes). Don't start `cargo clean` until it is done.
5. `cargo clean`.
6. The manual is also on the maintainer's site; when `docs/MANUAL.md` changes, it needs a
   copy there (the maintainer's site repo, `tools/agentdeck-manual.md` + its generator).

## Testing the window without touching the maintainer's app

- A ready demo with fake Claude/Codex panes: `tools/dev/demo/` (GUIDE.md).
- Helper scripts are in `tools/dev/` (see its README): `start-test.ps1`, `stop-test.ps1`,
  `shot.ps1`, `click.ps1`, `close.ps1`.
- Run the debug build with its own config folder: set `AGENTDECK_HOME` to a scratch folder
  and start `target\debug\agentdeck-app.exe` (`start-test.ps1` does this). Panes in that config can point at a scratch
  work folder.
- Drive consoles from the CLI: `agentdeck console start | send | wait | read | list`.
- Capture the window with `PrintWindow` (only that window, never the whole screen). Don't
  send synthetic clicks or keys to a window that isn't in front; ask the maintainer to click.
- To rebuild you must stop the whole test copy: the console host runs from the same exe.
  Stop by `target\…` path, then delete `<AGENTDECK_HOME>\state\host.json` (`stop-test.ps1`).
- Simulate a reboot by killing the test copy's processes (host and consoles too) and
  reopening: consoles that were open come back, Claude panes resume.

## Where things stand

Recent work (see `git log`): consoles that keep running when the window closes and come back
after a reboot; agents driving agents (`agentdeck console …`, MCP tools); inbox with Recent;
git worktree tasks; tab strip with fades, counts, wheel scroll and flares; built-in manual
(F1); OSC 7501; font zoom; Ctrl+click opens VS Code at the line; tab Rename/Restart/Close
others; branch and changes on each space; agent icons on tabs; the bottom bar.

The bottom bar (test version) shows the tab in front (icon, model, state; for Claude its
context, tokens, cost and a Spending card), the space's git, consoles needing you, today's
spend and the PC's CPU/RAM. The design mock is a canvas the maintainer has. Codex panes are
read by `codex_usage.rs` (tokens, context, plan use from `token_count` events); each part
of the bar can be turned off (`settings.bar`), and with dollars off it counts tokens.

Open items in `docs/IDEAS.md`; the big ones: answering agents from the phone (a page served
on the LAN/Tailscale), config sync across PCs (a synced config folder, per-PC paths via
variables and a local overrides file, secrets kept local), remote agents that outlive the
connection, tabs in their own windows.

Distribution (checked Dec 20, 2026):
- **winget**: PR microsoft/winget-pkgs#508561 ("New package: GerardoGrimaldi.AgentDeck
  version 0.1.20", fork branch `GerardoGrimaldi.AgentDeck-0.1.15`, installer from the v0.1.20
  GitHub release). The CLA is signed (Dec 20). Labels: Azure-Pipeline-Passed,
  Validation-Executable-Error (the post-install executable check failed on Dec 17, no
  details given), Needs-Attention, New-Package. Waiting for a volunteer moderator; if they
  ask about the executable error, fix and push to the same fork branch. Once merged, each new
  version is its own PR (manifests in `packaging/winget`). Not yet in `winget search`.
- **Microsoft Store, MSIX app** "Agent-Deck" (Partner Center product 9N83BRGHM6JX): submission 1
  (Dec 16, package v0.1.19) failed certification on Dec 25: policy 10.6.3 denied
  unvirtualizedResources for turning virtualization off entirely. v0.1.62 switches to targeted
  AppData exclusions; resubmit with its `msix-store` package and the text in
  `packaging/msix/justification.md`. Later versions: upload the `msix-store`
  artifact of the release run in Partner Center > Packages (see `docs/MSIX.md`).
- **Microsoft Store, EXE app** "AgentsDeck": entry exists, not started. Probably not needed if
  the MSIX app goes live. Its installer URL would be on the maintainer's site
  (`/agentdeck/download/`), which only holds v0.1.15.
- Latest release: v0.1.62 (Dec 25).

Known rough edges:
- Prices in `usage.rs` are list prices; on a subscription the dollars are "what it would
  cost on the API".
