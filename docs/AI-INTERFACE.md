# AI interface

> Status: **CLI and MCP server implemented** (milestones 1–6): `init path get validate schema space pane profile set
> autostart rm start stop status resolve import`. Plus `theme list|use|new|set|show`. Plus `mcp` (below). Plus `discover [--add N --space S]`. The window reloads within a second when the CLI (or anyone) changes
> the file. `agentdeck-app --edit <space>[/<pane>|/new] | new | profiles` opens the window with
> that editor showing, so an agent can hand the person a form instead of editing for them.
> Panes with `open_in = "embedded"` run inside the window: `agentdeck start`/`stop` ask the open
> window to do it (or open it), and `stop` is gentle there (Ctrl+C, then force; `--force` kills now). The generic `set <target> key.path=value` works on any field,
> `+=` appends to a list, `-key` removes a field; target `settings` edits app settings.

AgentDeck is meant to be configured by people **and** by AI agents. Everything the UI can
do, an agent can do, through one of three doors. All three go through `agentdeck-core`,
so the same validation, atomic save and backups apply, and the window updates live.

## 1. Files + AGENTS.md

On every start the app writes `Documents\AgentDeck\AGENTS.md`: what each file is, the
schema, the rules (validate before saving, never put secrets in plain text, ids are
slugs…), and examples. An agent started in that folder can just edit `agentdeck.toml`
or a theme file; the app hot-reloads it, or writes `<file>.error` if it's invalid.
`AGENTS.local.md` (never overwritten) is for the person's own notes.

JSON Schemas are written to `schema\config.schema.json` and `schema\theme.schema.json`.

## 2. CLI

All commands accept `--json` (machine output) and exit non-zero on error.

```
agentdeck get [--json]                        whole config
agentdeck validate [file]                     check without saving
agentdeck space list | add | export | import
agentdeck pane  list <space> | add | move <space>/<pane> <other space>
agentdeck set <space>[/<pane>] key.path=value…  change any field
agentdeck rm <space>[/<pane>]                 remove a space or a pane
agentdeck profile list | set | rm
agentdeck theme list | use <name> | set <token>=<value>… | new <name> --from <name>
agentdeck start|stop|restart <space>[/<pane>]
agentdeck autostart <space>[/<pane>] on|off  see STARTUP.md for every startup option
agentdeck status [--json]
agentdeck discover [--json]                  sessions found on this PC
agentdeck import <file>… [--write]
agentdeck task new <space> <name> [--from B] [--agent claude|codex|shell] [--shell] [--prompt "…"] [--account <profile>] [--repo <name|folder>]
agentdeck task repos <space> | init <space>                  the repos a space has; make one where there is none
agentdeck account list | add <name> [--agent claude|codex] | login <name> [--agent …]   logins your spaces can use
agentdeck task list | merge <task> | pr <task> | discard <task> --yes
agentdeck phone pair                       a one-time code and QR code for pairing a phone (5 minutes)
agentdeck phone status | restart           whether the page answers at its addresses; start it again
agentdeck phone list | revoke <id>           paired phones, or stop one from getting in
agentdeck console list                       consoles running inside AgentDeck
agentdeck console start <space>/<pane> [--prompt "…"]
agentdeck console send <space>/<pane> "text" [--no-enter] [--key esc|enter|tab|ctrl+c|up…]
agentdeck console wait <space>/<pane> [--quiet 5s] [--timeout 30m] [--lines N]
agentdeck console read [<space>/<pane>] [--lines N]
agentdeck console attach <space>/<pane>      take it over in this terminal (interactive; Ctrl+\ lets go)
agentdeck manual [topic]                     the user manual (or one section)
agentdeck mcp                                 run the MCP server on stdio
```

Examples:

```
agentdeck space add my-api --name "My API" --folder ~\code\api --color "#1565C0"
agentdeck space add my-api --template node --folder ~\code\api     # from a template (template list)
agentdeck space export my-api -o my-api.toml                         # no secrets / session ids / identity / home folder
agentdeck space import my-api.toml --folder ~\code\api              # also: drop the file on the window
agentdeck template list | save <space> <name> | rm <name>
agentdeck sync status | use <folder> | off                            # the same config on several PCs (a synced folder)
agentdeck forward add my-api --ssh dev@vps --local 5173 [--remote host:port]   # ssh -L kept running; also: forward list | rm <space> <port>
agentdeck pane add my-api dev --kind server --command "npm start" --autostart --ready-port 3000 --restart on-failure
agentdeck pane add my-api claude --agent claude --profile claude-work
agentdeck pane move my-api/dev other-space      # a pane to another space
agentdeck set my-api profile=claude-work git_identity.name="Ada" git_identity.email=ada@work.example
agentdeck theme set colors.accent=#FF7A1A shape.radius_panel=12 font.ui.size=14   # not on a built-in: theme new first
```

### Tasks (worktrees)

A task is a space whose folder is a `git worktree` of another space's repo, on the branch
`task/<name>`, in `<repo>-tasks/<name>` beside the repo. It shows nested under its space.
`task new` copies the agent settings (profile, flags) of the space's own Claude/Codex pane, and the
space's `profile` and `git_identity`, and starts it; `--prompt` types a first message once it settles. `merge` refuses while work isn't
committed, when the repo's folder is on another branch, or on conflicts (nothing changes
then). Give each helper agent its own task so they never edit the same files:

```
agentdeck task new myapp fix-login --agent codex --prompt "fix the login redirect"
agentdeck console wait myapp-fix-login/codex --quiet 10s --lines 40
```

### Agents driving other agents

Consoles of embedded panes live in AgentDeck's background console host, so they can be
started, typed into and read from any terminal, with or without the window open (an open
window shows a console started this way as a tab within a couple of seconds).

```
agentdeck pane add my-api review --agent codex                # once
agentdeck console start my-api/review --prompt "review src/x.rs; reply DONE when finished"
agentdeck console wait my-api/review --quiet 8s --lines 80    # quiet = done or waiting for you
agentdeck console send my-api/review "also check the tests"
agentdeck console read my-api/review --lines 40
```

- `send` types the text, then presses Enter a moment later (several lines go in as one paste
  when the program asked for bracketed paste, as Claude Code and Codex do).
- `wait` returns when the console printed nothing for `--quiet`, or ended; exit code 2 when
  `--timeout` passed first.
- Every hosted console has `AGENTDECK_CONSOLE=<space>/<pane>`, so a helper can report back:
  `agentdeck console send $env:AGENTDECK_CONSOLE "…"` from the parent, or the parent passes
  its own name in the prompt. `console read` without a target reads the console it runs in.

### A browser for agents

Agents get a browser (Microsoft Edge, through the Chrome DevTools Protocol): a **tab** in a
space of the window (WebView2; the person sees it, an agent can drive it while another tab is
in front) or a **headless** Edge (its own profile, no window). Never the person's own Edge and
logins: tabs share a profile in `state/browsers/tabs`, headless ones get `state/browsers/<id>`.
DevTools listen on 127.0.0.1 only; `state/browsers.json` lists the browsers.

```
agentdeck browser open --space <space> <url>    a tab in the window (--keep saves it as a pane); no --space: headless
agentdeck browser list                          tabs and headless browsers, with their DevTools ports
agentdeck browser read <id>                     the page as text; `elements` lists what can be clicked
agentdeck browser click <id> "Sign in"          a CSS selector or the words shown (real mouse)
agentdeck browser type <id> "Email" "a@b.c" --submit
agentdeck browser shot <id> page.png --full     a picture of the page
agentdeck browser log <id> | network <id>       console messages and errors | requests, failures included
agentdeck browser eval <id> "<js>" | cdp <id> <Method> '<json>' | devtools <id> | close <id>
```

- `click` and `type` take a CSS selector or the words on the page (a button's text, a field's
  label or placeholder) and use real mouse and key events; a link's next page is waited for.
- `read --json` / `elements` give each clickable element a selector (`[data-agentdeck="3"]`).
- Every page records its console messages, uncaught errors, failed loads and fetch/XHR calls
  from its first line (`log`, `network`; `--clear` to start over).
- `cdp` sends any DevTools command; `devtools` gives `http://127.0.0.1:<port>` for Playwright
  (`chromium.connectOverCDP`), Puppeteer (`browserURL`) or Chrome DevTools MCP (`--browserUrl`).
  Tabs share one browser: a page's `window.__agentdeckTab` says which tab it is.

### What the window does

Saved machines, setting up agents, a space's MCP servers and skills, restart, pop out and usage
are commands too (`agentdeck machine|agent|tools|git-account|split|restart|popout|usage`), so they work over MCP
through the `agentdeck` tool. `agent install` needs `confirm: true` there: it runs an installer
downloaded from the agent's maker. Installing and signing in run in the window, where the person
watches and types any password; `usage` is read from the window, so it has to be open.

## 3. MCP server

`agentdeck mcp` speaks the Model Context Protocol over stdio (official Rust SDK, `rmcp`).
Claude Code, Codex and Ollama-Claude panes AgentDeck starts get it for their session by
themselves (Settings → *Agents get AgentDeck's tools…*). For agents started elsewhere, register
it once, e.g. for Claude Code:

```
claude mcp add agentdeck -- agentdeck mcp
```

Codex (`~/.codex/config.toml`):

```toml
[mcp_servers.agentdeck]
command = "agentdeck"
args = ["mcp"]
```

| Tool | Does |
|---|---|
| `get_config` | whole config (env values that look secret are redacted) |
| `get_schema` | JSON Schema of the config, every field described |
| `list_spaces` | spaces and panes with what runs and live state |
| `upsert_space` | create/update a space (`previous_id` renames; panes kept unless `replace_panes`) |
| `upsert_pane` | create/update a pane (`previous_id` renames and fixes dependencies) |
| `delete` | remove a space or pane — needs `confirm: true` |
| `move_item` | reorder a space or a pane |
| `set` | any field by dotted path: `["startup.restart=on-failure", "tags+=web", "-icon"]` |
| `set_startup` | startup options as an object: `{"autostart": true, "depends_on": ["db"]}` |
| `set_profile` | create/update an env profile |
| `start` / `stop` / `status` | run control (through the window for embedded panes) |
| `read_pane_output` | last N lines of a console (also with the window closed) |
| `create_task` | a task (worktree on its own branch) with an agent or shell started in it and an optional first prompt |
| `list_tasks` | tasks with branch, base, folder and lines added/removed |
| `get_manual` | the user manual, or one section (`topic`), to explain AgentDeck to the person |
| `list_consoles` | consoles running inside AgentDeck: quiet for how long, ended or not |
| `start_in_background` | start an embedded pane without the window, optionally typing a first prompt once it settles |
| `send_to_pane` | type text (+ Enter, or keys like esc) into a console |
| `wait_for_pane` | wait until a console goes quiet or ends; returns how, and its last lines |
| `show_editor` | open an editor in the window so the person can review/fill it in |
| `list_themes` / `use_theme` / `get_theme_tokens` / `set_theme_tokens` | look (built-ins are copied to `<name>-custom` before changing) |
| `discover_sessions` | Claude Code / Codex sessions and Ollama models on this PC, newest first, with folder and panes using them |
| `add_discovered` | add one as a pane of a space (resumes in its folder, with the right Claude account profile) |
| `validate` | check a whole config (TOML) without saving |
| `list_repos` | the git repos of a space (what its Git view shows): branch, upstream, ahead/behind, staged / changed / conflict counts, a stopped merge |
| `git_status` / `git_diff` | one repo's files staged and not, its stashes; a file's diff as text; with `base`, what a branch adds to another (the files, or one file's diff) |
| `git_stage` / `git_unstage` / `git_discard` | stage, unstage or throw away files (`git_discard` needs `confirm`) |
| `git_commit` | commit what is staged, as the space's git identity |
| `git_sync` | fetch, pull (fast-forward only) or push with the space's login (push needs `confirm`) |
| `git_branch` / `git_merge` | switch, make or delete a branch (`confirm` if commits would be lost); merge one in, or abort a stopped merge (`confirm`) |
| `git_stash` | push, apply, pop or drop (`confirm`) a stash entry |
| `git_resolve` | settle a file in conflict through the three-way merge: ours, theirs or both where both sides changed |
| `browser_open` | a browser: a tab in a space of the window (`space`; `show` brings it to the front), temporary unless `keep` saves it as a browser pane of that space (`kind = "web"`, its `url`; only when the person asks), or a headless one; gives its id. An agent AgentDeck started (`AGENTDECK_CONSOLE` = its space/pane) opens and drives its own space's tabs only. `upsert_pane` with `kind = "web"` and `url`, then `start`, does the same with a name of your choice |
| `show_image` | show the person a file in the window: a picture (screenshot, chart), SVG, PDF or HTML page, as a browser tab brought to the front (`space`, or the space whose folder holds it) |
| `browser_list` | tabs and headless browsers with DevTools port, address and title |
| `browser_go` | go to an address, or `back` / `forward` |
| `browser_read` | the page's title, address, text (`max_chars`) and what can be clicked or filled, with selectors |
| `browser_click` / `browser_type` / `browser_press` / `browser_scroll` / `browser_wait` | act like a person: by CSS selector or the words shown |
| `browser_screenshot` | the page as an image (`full_page`; `file` saves it too) |
| `browser_eval` | run JavaScript in the page, get its value |
| `browser_console` / `browser_network` | console messages and errors; what it loaded and its fetch/XHR calls |
| `browser_cdp` | any Chrome DevTools Protocol command |
| `browser_devtools` | the DevTools address for Playwright, Puppeteer or Chrome DevTools MCP |
| `browser_close` | close a tab or stop a headless browser |
| `open_in_editor` | open a file in the person's editor (Settings → Editor), at a line |
| `agentdeck` | run any other CLI command with `--json` (templates, sync, forwards, accounts, profiles, tasks, doctor…); what removes or replaces something (and `stop --all`) needs `confirm`; making a phone pairing code is refused |

Safety rules built into the server:
- secrets (`env_from`, and env names that look like keys/tokens) are never returned;
- what deletes or can't be undone (`delete`, `git_discard`, pushing, aborting a merge, dropping a
  stash, the CLI's removing commands) requires `confirm: true`;
- every write is validated and backed up; the result returns the saved item.

### Glass and holiday lights over MCP

Call `get_theme_tokens` with `{}` for the active saved theme. Read `tokens.window`.
Send only the changes to `set_theme_tokens`. The first edit of a built-in theme
activates a custom copy. Close any unsaved theme preview to see external edits.

```json
{"tokens":["window.glass=true","window.christmas_lights=true","window.decoration=snowflakes","window.blink_lights=true","window.hover_opacity=15","window.card_glow=0","window.button_border=0"]}
```

Read back with `get_theme_tokens` to confirm. See [theme settings](THEMING.md)
for all seven styles and percentage controls.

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
