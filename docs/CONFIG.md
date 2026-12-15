# Configuration

> Status: **design** — this is the target format. Fields may still change before 1.0.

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

The folder can be moved with the `AGENTDECK_HOME` environment variable.
Nothing personal is stored in the install folder.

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
default_shell = "pwsh"            # pwsh | powershell | cmd | bash | <path>
open_in = "embedded"              # embedded | windows-terminal
restore_on_start = true

[profiles.claude-personal]
CLAUDE_CONFIG_DIR = '~\.claude-personal'

[profiles.claude-work]
CLAUDE_CONFIG_DIR = '~\.claude-work'

# ---------------------------------------------------------------- space
[[spaces]]
id     = "my-game"
name   = "My Game"
color  = "#7E57C2"
icon   = "gamepad"
folder = '~\Projects\my-game'
tags   = ["game", "personal"]

  [[spaces.panes]]
  id      = "dev"
  name    = "vite"
  kind    = "server"
  command = ["npm", "run", "dev"]
  autostart = true
  restart   = "on-failure"         # never | on-failure | always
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

## Pane fields

| Field | Type | Default | Meaning |
|---|---|---|---|
| `id` | slug | required | unique in the space |
| `name` | string | = id | tab title |
| `kind` | `console`\|`agent`\|`server` | `console` | affects icon, status detection, presets |
| `cwd` | path | space `folder` | working directory |
| `command` | string[] | default shell | argv; mutually exclusive with `agent` |
| `agent` | table | — | agent preset (below) |
| `env` | table | `{}` | extra env vars |
| `env_from` | table | `{}` | `NAME = "secret:<credential name>"` — read from Windows Credential Manager |
| `profile` | string | — | merges a named env set |
| `color`, `icon` | string | space's | tab color / icon |
| `autostart` | bool | `false` | start when the space opens |
| `restart` | enum | `never` | supervision policy |
| `open_in` | enum | settings | `embedded` or `windows-terminal` |
| `ready` | table | — | servers: `{ port = 5173 }`, `{ url = "…" }` or `{ output = "regex" }` |

## Agent presets

| `kind` | Builds |
|---|---|
| `claude` | `claude [--resume <resume>] [--model <model>] <flags…>` |
| `codex` | `codex [resume <resume>] <flags…>` |
| `ollama-claude` | `ollama launch claude --model <model> -- <flags…> [--resume <resume>]` |
| `custom` | `command` as given, marked as an agent for status/attention |

## Importing old launchers

`agentdeck import <file.bat|file.ps1>…` reads `cd`, `set`, `title` and the command line
(and Windows Terminal `new-tab` lists in `.ps1`) and proposes spaces/panes. It prints the
result and writes it only with `--write`.
