# Configuration

> Status: **implemented** (milestone 1) and validated on every load/save; the JSON Schema is
> written to `schema/config.schema.json`. Fields may still change before 1.0.
> Note: the app rewrites the file when it saves, so comments you add by hand are not kept yet.

## Where it lives

```
%USERPROFILE%\Documents\AgentDeck\
  agentdeck.toml          spaces, panes, profiles, settings
  themes\*.toml           themes (one file each)
  AGENTS.md               written by the app on start: instructions for AI agents
  schema\*.json           JSON Schemas for the files above (written by the app)
  backups\                last 20 versions of agentdeck.toml, rotated on every save
  *.error                 present only when a file failed to load: why
```

The folder can be moved with the `AGENTDECK_HOME` environment variable (a folder chosen like this is
never synced). Nothing personal is stored in the install folder.

### The same config on several PCs

`agentdeck sync use <folder>` puts the config file, the themes and the templates in a folder that
OneDrive, Dropbox or a git repository keeps in sync, and remembers on this PC where it is (in
`%LOCALAPPDATA%\AgentDeck\sync.txt`, which is never synced, so the folder can be elsewhere on each PC).
Only those three live there. What belongs to one PC stays in `Documents\AgentDeck`: the state of the
console process and the phone page (ports, tokens, paired phones), the logs, the backups, the schema.
On the first PC the folder is filled from its config; on the others, pointing at the folder uses the
config that is in it and keeps this PC's own in its backups (its custom themes and templates are added
to the folder). `agentdeck sync status` says where things are, `agentdeck sync off` gives the PC its own
copy again and leaves the folder to the others. Restart AgentDeck after changing it. Spaces can
differ in where their project is: write folders with `~` or a variable (`folder = '%PROJECTS%\api'`,
`PROJECTS` set on each PC) and `agentdeck doctor` lists the ones a PC does not have. If two PCs change
the file at once, the sync tool makes a conflict copy: keep one (a file that does not load is
reported, and the last good config keeps running).

## Rules

- Files are **TOML**. The app preserves comments and order when it saves.
- Every save is **validated first**, then written atomically (temp file → rename) with a
  backup. An invalid edit made outside the app is not applied: the app keeps the last
  good state and writes `agentdeck.toml.error`.
- `id`s are short slugs, unique within their parent; names are free text.
- Paths may use `~` and `%VAR%`.

## Full example

```toml
version = 1

[settings]
theme = "midnight"
theme_auto = false                # true: follow Windows' light or dark app mode
theme_dark = ""                   # theme in dark mode when theme_auto is on ("" = theme)
theme_light = ""                  # theme in light mode when theme_auto is on, e.g. "daylight"
default_shell = "pwsh"            # pwsh | powershell | cmd | bash | login | <path> (login = $SHELL, the default on Linux and macOS)
open_in = "embedded"              # embedded (tab in the window, default) | windows-terminal
background_consoles = true        # consoles live in a background process: they survive an
                                  # update, a close that keeps them, and reopen after a reboot
inbox_as_board = false            # true: the top bar's inbox button opens the board, not the list
ctrl_wheel_zoom = true            # Ctrl + mouse wheel sizes a console's text (Ctrl+= / - / 0 too)
open_files_in_vscode = true       # Ctrl+click on a file: the editor below, at its line (if installed)
editor = "code"                   # code | cursor | windsurf | zed, or your own: "rscode {file}" ({file} {line} {folder})
script_click = "ask"               # Ctrl+click on a script (.bat, .cmd, .ps1…): ask | editor | folder | run
picture_click = "ask"              # Ctrl+click on a picture: ask | tab | app | folder
trusted_script_folders = []       # folders whose scripts Ctrl+click runs without asking
agents_know_space = true          # agent panes get AgentDeck's MCP tools and a note on their space
sidebar_tools = true              # agents, MCP servers and skills of the space, under the spaces
bottom_bar = true                 # the bar under the consoles
hover_delay_ms = 300              # how long the mouse rests before a hover card opens

[settings.bar]                    # each part of the bottom bar (all on by default)
context = true                    # how full the agent's context is
tokens = true                     # tokens used, share read from the cache
dollars = true                    # false = tokens only (subscriptions)
plan = true                       # plan use (5 hours, week); off: Claude panes start without AgentDeck's status line
meter = "5h"                      # what the agent meter shows: "5h", "week" or "context" (a click on it changes this)
cost = "session"                  # what the cost chip shows: "session" or "today" (a click on it changes this)
git = true                        # branch and changed files
today = true                      # what the agents used today
load = true                       # CPU and memory (console in front, this PC)

[settings.startup]                # full reference: STARTUP.md
launch_with_windows = false
on_app_start = "autostart"        # nothing | autostart | restore
on_app_close = "ask"              # keep-running | stop-all | ask

[settings.shortcuts]              # keyboard shortcuts you changed (see MANUAL.md, "Moving around")
# next_tab = "Ctrl+J"             # actions: palette manual next_tab prev_tab move_tab_left move_tab_right
# manual = ""                     # next_space prev_space jump_space last_space font_bigger font_smaller
                                  # font_reset find sidebar board. An empty text turns one off.

[settings.phone]                  # a page for your phone (see MANUAL.md, "Phone")
enabled = false                   # serve it (from the background console process)
network = "tailscale"             # tailscale | lan | both: which address it listens on
port = 7878
bind = []                         # exact addresses instead of `network` (testing), like ["127.0.0.1"]
public = false                    # also from anywhere, no VPN on the phone (Tailscale Funnel; needs HTTPS)
public_hours = 4                  # turn `public` off by itself after this many hours (0 = leave it on)
public_read_only = false          # over the public address phones only watch: no typing
mute = []                         # spaces ("work") and consoles ("work/api") that don't notify phones

[settings.updates]                # from GitHub Releases, SHA-256 verified
check_on_start = true             # look for a new version when the window opens (once a day)
auto_install = false              # install it without asking (used after the next restart)

[git_logins.work]                 # saved git logins, to give to spaces (Git view → Manage logins…)
name = "Your Name"
email = "you@work.example"
icon = "work"                     # person (default), work, home, star or heart
gh_config = '~\.gh-work'          # a GitHub CLI login of its own (or ssh_key = '~\.ssh\id_work')

[profiles.claude-personal]
CLAUDE_CONFIG_DIR = '~\.claude-personal'

[profiles.claude-work]
CLAUDE_CONFIG_DIR = '~\.claude-work'
CODEX_HOME = '~\.codex-work'

# ---------------------------------------------------------------- space
[[spaces]]
id     = "my-game"
name   = "My Game"
color  = "#7E57C2"
icon   = "gamepad"
folder = '~\Projects\my-game'
tags   = ["game", "personal"]
profile = "claude-personal"        # the agent account of every pane here (a pane's own profile wins)
git_identity = { name = "Ada", email = "ada@home.example", ssh_key = '~\.ssh\id_home' }
startup = { autostart = true, on_open = "autostart-panes", order = 10 }

  [[spaces.panes]]
  id      = "dev"
  name    = "vite"
  kind    = "server"
  command = ["npm", "run", "dev"]
    [spaces.panes.startup]
    autostart = true
    restart   = "on-failure"       # never | on-failure | always
    ready     = { url = "http://localhost:5173" }

  [[spaces.panes]]
  id      = "claude"
  name    = "Claude"
  kind    = "agent"
  profile = "claude-personal"
  agent   = { kind = "claude", resume = "<session-id or name>" }

  [[spaces.panes]]
  id    = "local"
  name  = "Claude on local model"
  kind  = "agent"
  env   = { CLAUDE_CODE_AUTO_COMPACT_WINDOW = "262144" }
  agent = { kind = "ollama-claude", model = "<ollama model>", flags = ["--bare"] }

  [[spaces.panes]]
  id      = "shell"
  name    = "shell"
  kind    = "console"
  open_in = "windows-terminal"
```

## Accounts per space

A space can say who its agents log in as and who its commits come from, so a work space and a
personal space never mix:

| Field | Type | What it does |
|---|---|---|
| `profile` | string | the **agent account**: a profile (named set of variables) applied to every pane of the space. Put `CLAUDE_CONFIG_DIR` in it for a Claude login and `CODEX_HOME` for a Codex one. A pane's own `profile` is applied after it and wins where both set the same variable; a pane's `profile = ""` means this computer's own login |
| `git_identity.name` | string | name on commits (`GIT_AUTHOR_NAME`, `GIT_COMMITTER_NAME`) |
| `git_identity.email` | string | email on commits (`GIT_AUTHOR_EMAIL`, `GIT_COMMITTER_EMAIL`) |
| `git_identity.ssh_key` | path | private key git uses over SSH (`GIT_SSH_COMMAND=ssh -i … -o IdentitiesOnly=yes`) |
| `git_identity.gh_config` | path | folder of this space's GitHub CLI login (`GH_CONFIG_DIR`); run `gh auth login` once in a pane of the space |

Everything is set as environment variables of the programs the space runs, in this order, the
later one winning: the space's `profile`, its `git_identity`, the pane's `profile`, the pane's `env`.
Only what is set is applied; no secret is stored (the key file and the GitHub login stay where
they are). A task (worktree) space copies the account and identity of the space it came from.
It applies to programs run on this PC: panes over SSH, in WSL or in Docker do not receive it.
`agentdeck doctor` warns when the key file or the GitHub folder is missing.

## Pane fields

| Field | Type | Default | Meaning |
|---|---|---|---|
| `id` | slug | required | unique in the space |
| `name` | string | = id | tab title |
| `kind` | `console`\|`agent`\|`server`\|`web` | `console` | affects icon, status detection, presets; `web` is a browser tab (below) |
| `url` | string | — | a `web` pane's page: its browser tab opens it (typing another address in the tab keeps that one) |
| `cwd` | path | space `folder` | working directory |
| `command` | string[] | default shell | argv; mutually exclusive with `agent` |
| `agent` | table | — | agent preset (below) |
| `env` | table | `{}` | extra env vars |
| `env_from` | table | `{}` | `NAME = "secret:<credential name>"` — read from the system's secret store at launch. Windows: `cmdkey /generic:<credential name> /user:agentdeck /pass`. Linux: `secret-tool store --label="AgentDeck <credential name>" agentdeck <credential name>`. macOS: `security add-generic-password -a agentdeck -s <credential name> -w` |
| `profile` | string | — | merges a named env set |
| `color`, `icon` | string | space's | tab color, and its picture instead of the one for what it runs (`server`, `shell`, `check`, `play`, `git`, `web`, `ssh`, an agent's name) (Claude Code panes: kept in step with the session's `/color`, nearest of its 8 colors) |
| `font_size` | number | space's, then theme's | terminal font size in points (spaces have it too) |
| `font` | string | theme's console font | console font of this pane (an installed font name) |
| `open_in` | enum | settings | `embedded`: a terminal tab inside the AgentDeck window — it ends when the window closes. `windows-terminal`: a colored Windows Terminal tab that keeps running on its own |
| `remote` | table | — | run the pane over SSH, in WSL or in a Docker container instead of on Windows (below) |
| `forward` | table | — | keep a port forward running (`ssh -N -L`), see "Port forwards" below; instead of `command`, `agent` and `remote` |
| `startup` | table | all off | autostart, delay, `depends_on`, `ready` check, restart policy and backoff, stop behavior, pre-start command, notifications — see [STARTUP.md](STARTUP.md) |

Spaces also have a `startup` table (autostart on app start, behavior on open/close,
order, delay, day/hour window, skip-if-folder-missing). App-wide defaults are in
`[settings.startup]`. Full reference: [STARTUP.md](STARTUP.md).

## Browser panes

A `web` pane is a browser tab of the window showing a page, like a docs site or your dev server:

```toml
[[spaces.panes]]
id = "app"
name = "App"
kind = "web"
url = "http://localhost:3000"
startup = { autostart = true, depends_on = ["api"] }
```

It has no `command`, `agent`, `remote` or `forward`. Starting it opens its tab; stopping or
closing the tab closes it (the pane stays). `agentdeck pane add <space> <id> --url <address>` adds one. A browser tab of the window is such a
pane (except the ones from **+ → Temporary browser**, which are not saved): one an agent is asked to keep, or a link in a saved tab opens as a new window, is added as `page-N` (tabs agents open otherwise are temporary). Agents drive its page like any browser
tab (`browser_*` MCP tools, `agentdeck browser … <space>/<pane>`).

## Agent presets

| `kind` | Builds |
|---|---|
| `claude` | `claude [--resume <resume>] [--model <model>] <flags…>` |
| `codex` | `codex [resume <resume>] <flags…>` |
| `ollama-claude` | `ollama launch claude --model <model> -- <flags…> [--resume <resume>]` |

`agent.program` overrides the program path when it isn't on PATH
(e.g. `program = '%LOCALAPPDATA%\Programs\Ollama\ollama.exe'`).
| `custom` | `command` as given, marked as an agent for status/attention |

## The "+" menu

The **+** at the end of the tabs lists the panes you can open and, under *New*, makes a pane in
one click and starts it. It always offers *New pane…*, a temporary terminal and browser, your installed agents and an SSH box; `[[settings.quick_add]]`
adds your own after them (at most 12 entries; also in Settings → The + menu):

```toml
[[settings.quick_add]]
label = "Codex"
kind = "codex"                    # terminal | claude | codex | command | ssh | ask-ssh

[[settings.quick_add]]
label = "Dev server"
kind = "command"                  # a program run in a pane
command = ["npm", "run", "dev"]

[[settings.quick_add]]
label = "Prod box"
kind = "ssh"                      # a shell on this machine (user@host, or a name from ~/.ssh/config)
ssh = "deploy@prod.example.com"

[[settings.quick_add]]
label = "SSH to…"
kind = "ask-ssh"                  # a box to type the machine in
icon = "ssh"                      # optional; see below
```

`icon` is one of `claude`, `codex`, `ollama`, `agent`, `server`, `shell` (or `terminal`), `ssh`,
`git`, `play`, `check`, `web`, `antigravity`, `gemini`, `copilot`, `opencode`; left out, the one that fits `kind` is used. The new pane gets an id that is free in the
space (`terminal`, `terminal-2`…) and runs as the space does (its folder, its account).

## Port forwards

A pane with a `forward` keeps `ssh -N -L` running: a port of this PC reaches a port on another
machine. It makes its own command, so it has no `command`, `agent` or `remote`.

```toml
  [[spaces.panes]]
  id   = "fwd-5173"
  kind = "server"
  forward = { ssh = "dev@vps.example", local = 5173, remote = "localhost:5173" }   # port, identity optional
  startup = { autostart = true, restart = "always", ready = { port = 5173 } }
```

`agentdeck forward add` and *Edit space → Port forwards* write this for you (with the start and
restart settings above). The ssh host cannot start with `-`, the local port is 1024 or more, and
two forwards cannot use the same local port.

## Remote panes (SSH, WSL, Docker)

A pane with a `remote` table runs somewhere else; its command or agent runs there, and a
console pane opens a login shell there. Set one of `ssh`, `wsl` or `docker`.

```toml
[[spaces.panes]]
id = "vps"
kind = "console"
[spaces.panes.remote]
ssh = "deploy@my-server"   # or a Host from ~/.ssh/config
port = 2222                # optional
identity = "~/.ssh/id_ed25519"  # optional (ssh -i)
dir = "~/app"              # optional: folder on the server
persist = true             # optional: keep it running on the server (tmux) when the connection drops

[[spaces.panes]]
id = "linux-dev"
command = ["npm", "run", "dev"]
[spaces.panes.remote]
wsl = "Ubuntu"             # "" = the default distribution
# dir = "~/app"            # optional; empty = the space folder as seen from WSL

[[spaces.panes]]
id = "in-container"
[spaces.panes.remote]
docker = "my-container"    # a running container (docker exec -it); bash, else sh
dir = "/app"               # optional: folder inside it (docker exec -w)
```

**Saved machines.** A machine is written once and panes name it:

```toml
[[machines]]
id = "home-box"
name = "Home box"          # optional
ssh = "dev@home-box"       # or a Host from ~/.ssh/config
port = 2222                # optional
identity = "~/.ssh/id_ed25519"  # optional
dir = "~/app"              # optional: folder new consoles start in
keep = true                # optional: keep consoles running in tmux

[[spaces.panes]]
id = "shell"
kind = "console"
[spaces.panes.remote]
machine = "home-box"
attach = "work"            # optional: a tmux session already on the server
```

The machine's `ssh`, `port`, `identity` and `keep` are copied into each pane that names it when
the config is read or saved, so change them on the machine. `dir` is copied when the console is
made. No passwords or keys are stored.

**Surviving a dropped connection.** With `persist = true` (ssh only) the program runs inside `tmux` on
the server (tmux must be installed there), in a session called `agentdeck-<space>-<pane>`; its
status bar is off. If the link drops (a laptop that sleeps, the Wi-Fi changes), ssh notices within
about a minute (keep-alives every 15 s), the program keeps running on the server, and AgentDeck
reconnects by itself and attaches to the same session. It keeps trying for as long as it takes, up
to 30 s apart, and it only does so for a connection that had been up: a wrong host or a refused key
follows the pane's normal restart policy and its limit. Ending the program (or the shell) on
the server ends the session, and the pane. Stopping the pane or closing its tab only disconnects
(no Ctrl+C is sent, whatever `stop_signal` says): the program carries on there. The console's scrollback is tmux's (Ctrl+B then `[`).
Port forwards (below) reconnect the same way.

SSH uses Windows' own `ssh.exe`, so keys, the SSH agent and `~/.ssh/config` work as they do in
a terminal. Hosts from `~/.ssh/config`, installed WSL distributions and running Docker containers are
listed in **Discover → SSH / WSL / Docker**, ready to add as a pane. To reconnect when a connection drops, set
the pane's `startup.restart = "on-failure"` (ssh exits with 255 when it loses the server).

## Importing old launchers

`agentdeck import <file.bat|file.ps1>…` reads `cd`, `set`, `title` and the command line
(and Windows Terminal `new-tab` lists in `.ps1`) and proposes spaces/panes. It prints the
result and writes it only with `--write`.
