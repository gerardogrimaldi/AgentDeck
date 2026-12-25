# AgentDeck — plan

A Rust desktop app that gathers your terminals, coding agents and dev servers into
**spaces**, configured visually, themed to the last pixel, and fully drivable by an AI.

It replaces a desktop full of `.bat` launchers (one per agent session / server) with
one window.

---

## 1. Problem

Typical setup this replaces:

- one `.bat` per agent session: `cd <folder>`, set a few env vars
  (`CLAUDE_CONFIG_DIR`, model settings…), run `claude --resume <id>` or `codex resume <id>`;
- one `.ps1` that opens Windows Terminal with N colored tabs (servers + agents for one project);
- a local-model launcher (`ollama launch claude --model … -- …`).

Every launcher is the same shape: **name, color, folder, env, command, optional session id**,
and some are **groups** that belong together. Nothing is searchable, nothing knows what is
already running, and resuming breaks when the folder is wrong.

## 2. Goals

1. **Spaces** — a space is a project: a set of *panes* (console, agent, server) with
   folder, env, command, color, icon, autostart and restart policy.
2. **Visual configuration** — create/edit/reorder spaces and panes in the UI: forms, color
   pickers, drag to reorder, live preview. No hand-editing required (but always possible).
3. **Config lives in the user's Documents** — `Documents\AgentDeck\` — plain, readable
   TOML, so it survives reinstalls and can be backed up/synced. Never inside the app folder.
4. **AI interface** — an AI agent can read and change the whole configuration safely:
   documented schema, a CLI with JSON output, and an MCP server. Changes show up live.
5. **Ultra-configurable look** — every color, font, size, radius, spacing, border,
   transparency is a theme token; themes are files, hot-reloaded, editable in the UI.
6. **Search everything** — command palette (Ctrl+K): spaces, panes, discovered sessions,
   actions, themes.
7. **Auto-discovery** — find agent sessions already on the PC (Claude Code in every config
   dir, Codex, Ollama models) and offer them as panes in one click.
8. **Live status** — which panes are running, idle, exited, failed.
9. **Import** existing `.bat` / `.ps1` launchers once.
10. **Mega-configurable startup** — per app, space and pane: autostart on app start (or not),
    launch with Windows, restore last session, start order, delays, dependencies
    ("start the API after the DB is ready"), readiness checks (port/URL/output), restart
    policy with backoff, how to stop, what happens on close. See [STARTUP.md](STARTUP.md).

Non-goals (for now): remote machines, cloud sync, multi-user.

## 3. Architecture

```
agentdeck/                      (cargo workspace)
  crates/
    agentdeck-core/             no UI: model, config IO, validation, discovery,
                                process supervision, launch, import
    agentdeck-app/              the window (eframe / egui)       → agentdeck.exe
    agentdeck-cli/              `agentdeck` subcommands + `agentdeck mcp`
  schema/
    config.schema.json          generated from the Rust types (schemars)
    theme.schema.json
  examples/                     example config + themes (no personal data)
  docs/
```

**Single source of truth = the files in `Documents\AgentDeck\`.**
The window, the CLI and the MCP server all go through `agentdeck-core`, which validates
and writes atomically (write temp → rename, keep `.bak`). The window watches the folder
(`notify`) and reloads on any change, so edits from an AI, the CLI or a text editor appear
immediately. If a file is invalid the app keeps the last good state and writes
`<file>.error` explaining why.

### Tech choices

| Need | Choice | Why |
|---|---|---|
| Window/UI | `eframe` + `egui` | Pure Rust, fast, every visual is code-styleable (Visuals/Style), easy forms |
| Embedded terminals | `alacritty_terminal` (VT parser/grid) + `portable-pty` (ConPTY) rendered in egui (`egui_term` as starting point) | Real terminals inside the window, like herdr |
| Config | `serde` + `toml_edit` | Keeps comments/order when the app rewrites a file |
| Schema for AI | `schemars` → JSON Schema | Generated from the same structs, never out of date |
| Search | `nucleo` | Fast fuzzy matcher (used by Helix) |
| Processes | `sysinfo` | Running/exited status, PIDs |
| File watch | `notify` | Live reload |
| MCP | `rmcp` (official Rust MCP SDK) | AI clients (Claude Code, Codex, Hermes…) connect over stdio |
| Toolchain | `stable-x86_64-pc-windows-gnu` | Builds without Visual Studio / admin rights |

## 4. Data model

```
Workspace
 ├─ settings   (theme, font, keybinds, default shell, behavior)
 ├─ profiles   named env sets, e.g. claude-personal → CLAUDE_CONFIG_DIR=…
 └─ spaces[]
     ├─ id, name, color, icon, folder, tags
     ├─ startup: autostart, on_open/on_close, order, delay, when
     └─ panes[]
         ├─ id, name, kind: console | agent | server
         ├─ cwd (defaults to the space folder), env, profile
         ├─ command  (argv list)  — or agent = { kind: claude|codex|ollama-claude, resume, model, flags }
         ├─ color, icon
         ├─ startup: autostart, delay, depends_on, ready check, restart/backoff, stop (STARTUP.md)
         ├─ open_in: embedded | windows-terminal
         └─ ready: { port | url | output-match } (servers: when is it "up")
```

Details and full examples: [CONFIG.md](CONFIG.md).

## 5. The window

```
┌──────────────┬──────────────────────────────────────────────────────┐
│ SPACES       │  My Game ▸ [agent: claude ●] [server: vite ●] [+]    │
│ ● My Game    │ ┌──────────────────────────────────────────────────┐ │
│ ● Work API   │ │                                                  │ │
│ ○ Notes      │ │   embedded terminal (or "opened in Windows       │ │
│              │ │   Terminal" card with focus/stop buttons)        │ │
│ DISCOVERED   │ │                                                  │ │
│  "my-api" 2h │ └──────────────────────────────────────────────────┘ │
│  codex 1d    │                                                      │
│ [+ space]    │  status: 2 running · theme: midnight · Ctrl+K search │
└──────────────┴──────────────────────────────────────────────────────┘
```

- **Sidebar**: spaces (colored, running dots), discovered sessions, drag to reorder.
- **Space view**: tabs = panes; split horizontally/vertically; each pane embedded terminal.
- **Editors** (side sheet): space editor, pane editor (command builder with agent presets,
  folder picker, env table, profile select, color/icon picker), theme editor with live preview.
- **Command palette** Ctrl+K: fuzzy over everything + actions ("start all in space",
  "restart server", "switch theme", "pin discovered session").
- **Settings**: keybinds, default shell, startup (launch with Windows, nothing/autostart/restore,
  what to do on close). Space and pane editors each have a *Startup* section. See [STARTUP.md](STARTUP.md).

## 6. Theming

Themes are TOML files in `Documents\AgentDeck\themes\`. Every visual is a token:
colors (backgrounds, text, accents, borders, selection, status colors, 16 ANSI terminal
colors), fonts (UI + mono, sizes), radii, spacing, border widths, shadows, window opacity,
sidebar width, tab style. Edit in the UI theme editor (live) or in the file (hot reload).
Ships with a few built-in themes; any theme can be duplicated and edited.
Details: [THEMING.md](THEMING.md).

## 7. AI interface

Three layers, all going through the same validated core:

1. **Files + docs** — `Documents\AgentDeck\AGENTS.md` (written by the app on start) explains
   the folder, the schema and the rules, so any coding agent opened there knows what to do.
   JSON Schemas sit next to the config.
2. **CLI** — `agentdeck space add …`, `agentdeck pane set …`, `agentdeck theme set …`,
   `agentdeck validate`, `agentdeck get --json`; every command has `--json` output and
   non-zero exit codes on error.
3. **MCP server** — `agentdeck mcp` (stdio). Tools: `get_config`, `list_spaces`,
   `upsert_space`, `upsert_pane`, `delete_pane`, `set_theme_tokens`, `start_pane`,
   `stop_pane`, `pane_status`, `read_pane_output`, `discover_sessions`, `validate`.
   Add it to Claude Code / Codex / Hermes and say "add a space for project X with a vite
   server and a Claude agent".

Details: [AI-INTERFACE.md](AI-INTERFACE.md).

## 8. Milestones

Each one ends usable.

0. ✅ **Setup** — Rust (GNU toolchain), workspace, CI build on GitHub Actions, docs.
1. ✅ **Core + CLI** — model, config in Documents, validation, atomic save, JSON schema,
   launch a pane in Windows Terminal (colored tab, title, cwd, env). `agentdeck import`
   for `.bat`/`.ps1`. → already replaces the `.bat` files.
2. ✅ **Window v1** — sidebar of spaces, pane cards, start/stop/status, open in Windows
   Terminal, command palette, live reload. Startup engine: autostart, order, delays,
   depends_on, ready checks, restart/backoff, launch with Windows.
3. ✅ **Visual editors** — space/pane editors, profiles, drag reorder.
4. ✅ **Theming** — tokens, theme files, theme editor with live preview, built-in themes.
5. ✅ **Embedded terminals** — ConPTY + alacritty_terminal in egui, tabs and splits.
6. ✅ **AI** — AGENTS.md generation, MCP server, output reading.
7. ✅ **Discovery + live status** — Claude/Codex/Ollama sessions, running detection.
8. **Polish** — tray icon, global hotkey, restore on start, installer/portable zip.

## 9. Risks

- **Embedded terminals on Windows** (ConPTY + rendering) are the hardest part → milestone 5,
  with Windows Terminal launch as the fallback that always works.
- **Agent session files are internal formats** of Claude Code / Codex → parse defensively,
  read-only, skip what doesn't parse.
- **Resume depends on the folder** the session started in → discovery reads the real `cwd`.
- **Secrets**: env values can hold keys. The config supports `env_from = "secret:NAME"`
  (Windows Credential Manager) so keys never sit in plain TOML, and the MCP server never
  returns secret values.
- **Public repo**: only code, docs and examples. Personal config stays in Documents.

## Herdr layouts and remote sessions

See the [compatibility and telemetry plan](HERDR-COMPATIBILITY-PLAN.md) for implementation milestones and live verification criteria.
