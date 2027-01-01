# AgentDeck — this folder

<!-- Written by AgentDeck on every save. Edits here are overwritten.
     Put your own notes in AGENTS.local.md (never touched). -->

This folder is **AgentDeck's whole configuration**. AgentDeck groups terminals, coding
agents and dev servers into **spaces** and starts them (in Windows Terminal tabs for now).
If someone asks you to "add a space", "start the API with the DB", "make the server
restart on crash", you do it here.

## Files

| File | What |
|---|---|
| `agentdeck.toml` | spaces, panes, profiles, settings — the only file you normally change |
| `schema/config.schema.json` | JSON Schema of `agentdeck.toml` (generated, always current) |
| `backups/` | previous versions, one per save, last 20 kept |
| `agentdeck.toml.error` | present only when the file failed to load: why |
| `state.json` | what was running (used by on_app_start = "restore") |
| `state/` | requests from the CLI to the window, and "ready" markers (internal) |
| `logs/agentdeck.log` | what ran, where, how it ended, errors (for troubleshooting) |
| `themes/` | your themes (`<name>.toml`); built-ins: midnight, daylight, ember, forest, neon, high-contrast |
| `schema/theme.schema.json` | every theme token |

## Prefer the CLI

It validates, backs up and writes atomically. Every command takes `--json`.

```
agentdeck get --json                         whole config
agentdeck validate                           check agentdeck.toml
agentdeck space add <id> --name "…" --folder <path> --color "#RRGGBB"   (--template node|python|rust|agents|<yours>)
agentdeck sync status|use <folder>|off   (config shared between PCs through a synced folder)
# saved ssh machines: `[[machines]]` (id, ssh, port, identity, dir, keep) in the config; a pane uses
# one with `remote.machine = "<id>"`, and `remote.attach` names a tmux session already there
agentdeck machine list|hosts|add <id> user@host|set <id> …|rm <id>|test <id>|sessions <id>|open <id> [--attach <session>]
agentdeck agent list|install <agent>|login <agent>   (install runs a downloaded script: ask first)
agentdeck tools list <space>|off <space> <name>|on <space> <name>|copy <space> <skill> <login folder>
agentdeck git-account list|set <name> key=value …|rm <name>|use <name> <space>
agentdeck split <space> claude=60 server,tests   (each argument a column, up to 4 panes; --off)
agentdeck restart <space>/<pane> | popout <space>/<pane> | usage
agentdeck forward add <space> --ssh user@host --local <port> [--remote host:port] | forward list | forward rm <space> <port>
agentdeck space export <id> -o file.toml | space import file.toml | template list|save|rm   (share a space, no secrets)
agentdeck pane add <space> <id> --kind server --command "npm run dev" --autostart --ready-port 5173
agentdeck pane add <space> <id> --agent claude --resume <session> --profile <profile>
agentdeck set <space>[/<pane>] key.path=value …     e.g. startup.restart=on-failure
agentdeck set settings startup.on_app_start=restore
agentdeck profile set <name> KEY=value …
agentdeck set <space> profile=<name> git_identity.name="…" git_identity.email=…   (an account per space)
agentdeck rm <space>[/<pane>] --yes
agentdeck start <space>[/<pane>] [--dry-run]   skips panes already running
agentdeck stop <space>[/<pane>] [--force] | --all   (inside the window: Ctrl+C first)
agentdeck status [--json]                    running / waiting / stopped per pane
agentdeck resolve <space>/<pane> --json      what would run (secrets hidden)
agentdeck discover [--json]                  Claude/Codex sessions + Ollama models on this PC
agentdeck discover --add <n|id> --space <s>  add one as a pane
agentdeck update [--check]                   update AgentDeck from GitHub Releases
agentdeck doctor [--json]                    check this PC (programs, folders, sessions, errors)
agentdeck theme list | use <name> | new <name> --from <name> | show
agentdeck theme set colors.accent=#FF7A1A shape.radius_panel=12   (the theme in use; not built-ins)
agentdeck set settings theme_auto=true theme_dark=midnight theme_light=daylight   (follow Windows light/dark)
```

## Handing work to another agent

Consoles inside AgentDeck can be driven from any terminal (the window need not be open):

```
agentdeck console start <space>/<pane> --prompt "the task"   start it in the background, type the task
agentdeck console wait <space>/<pane> --quiet 8s --lines 80  until it goes quiet (done / waiting) or ends
agentdeck console send <space>/<pane> "more text"            type + Enter (--key esc, --no-enter)
agentdeck console read <space>/<pane> --lines 60             what it shows now
agentdeck console list                                       consoles running, quiet for how long
agentdeck phone pair | list | revoke <id>             pair a phone with the phone page (QR code), list or revoke phones
agentdeck phone status | restart                      whether the phone page answers; start it again
```

A console knows its own name in `AGENTDECK_CONSOLE`.

Give a helper its own branch so it never edits your files: `agentdeck task new <space> <name>
--agent codex --prompt "…"` makes a git worktree beside the repo (branch `task/<name>`) as a
space nested under `<space>`; its consoles are `<space>-<name>/codex` (or `/claude`, `/shell`).
`agentdeck task list | merge | pr | discard --yes` finish it. Add a pane first if needed
(`agentdeck pane add <space> <id> --agent codex`). `--account <profile>` makes the task's agents
log in as another account; `--repo <name>` picks the repository when the space has several
(`agentdeck task repos <space>` lists them, `task init <space>` makes one where there is none); `agentdeck account list | add | login` manage the logins.

## A browser to use

AgentDeck gives agents a browser (Edge on Windows, Chrome or Chromium elsewhere, through DevTools): a tab in a space of the window,
where the person sees it, or a headless one. Use it to check a web app you build.

```
agentdeck browser open --space <space> <url>    a tab in the window (the person sees it); no --space: headless
agentdeck browser list                          tabs and headless browsers, with their DevTools ports
agentdeck browser read <id>                     the page as text; `elements` lists what can be clicked
agentdeck browser click <id> "Sign in"          a CSS selector or the words shown (real mouse)
agentdeck browser type <id> "Email" "a@b.c" --submit
agentdeck browser shot <id> page.png --full     a picture of the page
agentdeck browser log <id> | network <id>       console messages and errors | requests, failures included
agentdeck browser eval <id> "<js>" | cdp <id> <Method> '<json>' | devtools <id> | close <id>
```

Ids: a tab is `<space>/<pane>` (`open --space` makes a temporary one named `view-N`, gone when closed; with `--keep` it is saved as a browser pane of the space, `kind = "web"`, named `page-N`), a headless browser `headless-N`. To name it yourself: `agentdeck pane add <space> <id> --url <address>` then `agentdeck start <space>/<id>`. `devtools` gives the address
(`http://127.0.0.1:<port>`) for Playwright (`connectOverCDP`), Puppeteer or Chrome DevTools MCP.

Editing `agentdeck.toml` by hand is fine too; run `agentdeck validate` afterwards.

## MCP

Use `get_theme_tokens` to read the active saved theme and `set_theme_tokens` to change it. Glass and holiday controls are under `tokens.window`, for example `window.glass=true`, `window.christmas_lights=true`, `window.decoration=stars`.

AI agents can also use the MCP server: `claude mcp add agentdeck -- agentdeck mcp`.
Tools: get_config, list_spaces, upsert_space, upsert_pane, set, set_startup, set_profile,
delete (confirm: true), move_item, get_schema, start, stop, status, read_pane_output,
show_editor, open_in_editor, themes, validate, list_repos, git_status, git_diff, git_stage,
git_unstage, git_discard, git_commit, git_sync, git_branch, git_merge, git_stash, git_resolve,
discover_sessions, add_discovered, get_manual, list_consoles, start_in_background, send_to_pane,
wait_for_pane, create_task, list_tasks, and the browser: browser_open, browser_list,
browser_go, browser_read, browser_click, browser_type, browser_press, browser_scroll,
browser_wait, browser_screenshot, browser_eval, browser_console, browser_network, browser_cdp,
browser_devtools, browser_close, and show_image (show the person a picture, SVG, PDF or HTML
file as a browser tab of their space). A tab from browser_open is temporary: pass keep only when
the person asks to keep it as a browser pane. Use your own space's tabs, not another space's.

## Rules

- ids are slugs: lowercase `a-z 0-9 - _`, unique (panes: unique within their space).
- A pane has `command` (argv list) **or** `agent` (`claude` | `codex` | `ollama-claude`),
  not both (`agent.kind = "custom"` + `command` marks a custom program as an agent).
- Never write secrets (API keys, tokens, passwords) into this folder. Use
  `env_from = { NAME = "secret:<credential>" }`; the person stores the value with
  `cmdkey /generic:<credential> /user:agentdeck /pass`.
- Durations are strings: `500ms`, `2s`, `10m`, `1h`. Colors: `#RRGGBB`.
- Startup options (autostart, delay, depends_on, ready, restart, backoff…):
  https://github.com/gerardogrimaldi/AgentDeck/blob/main/docs/STARTUP.md
- Full format: https://github.com/gerardogrimaldi/AgentDeck/blob/main/docs/CONFIG.md

### Workspace controls over MCP

Call `list_themes`, then `use_theme` with a name such as mission-control, lunar, blueprint, desktop-98, outrun or soda-pop. Read `get_theme_tokens` and send only changes to `set_theme_tokens`. For example:

```json
{"tokens":["layout.sidebar_right=true","layout.editor_left=true","layout.status_position=top","layout.comic_cards=true","layout.tab_style=underline","layout.card_gap=10","layout.board_gap=8","layout.workspace_padding=20"]}
```

The global settings.bottom_bar switch must be on for top or bottom placement. Choose hidden to suppress it just for this theme. Close unsaved previews first. Read back tokens.layout to verify.

Use get_theme_tokens to check tokens.artwork. For files already in themes/artwork, call set_theme_tokens with e.g. {"tokens":["artwork.desktop=true","artwork.inset=21","artwork.wallpaper=aurora.svg","artwork.shell=terminal.svg"]}. Other file fields are sidebar, toolbar, folder, agent, claude and codex. Adjust opacity, x and y from 0 to 1, scale from 1 to 4, blur from 0 to 16 and inset from 0 to 64.

Set layout.terminal_opacity (0.25 to 1) for see-through terminal backgrounds.


## Layout packages

Use list_layouts before changing a layout. install_layout takes name and source (absolute folder, JSON or ZIP path, or GitHub URL). Inspect the returned component report. Installation leaves the layout inactive. Only activate trusted scripts. use_layout takes name and switches the running UI. Use default to restore the standard desktop. Layouts share the configured home.

## Machine telemetry

Call `machine_telemetry` with {} to list the local machine (@local) and unique configured targets. Match opaque IDs in Machines. Call `set_machine_telemetry` with {"id":"<remote id>","enabled":true,"confirm":true} only when the user has said they want periodic connections to that target. Use false to disable. Call `refresh_machine_telemetry` with {} to request an asynchronous poll. The GUI must be running. A queued refresh does not imply a successful reading.

Each machine has id, transport, enabled, failed, stale, age_seconds and a nullable sample. Sample at is Unix seconds, cpu is percent, memory_used, memory_total, disk_available and disk_total are bytes. Missing readings are null. A failed poll can retain the last valid sample. Check both failed and stale before reporting current values. Remote settings are local to this AgentDeck home.
