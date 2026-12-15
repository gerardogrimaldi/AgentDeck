# AI interface

> Status: **CLI implemented** (milestone 1): `init path get validate schema space pane profile set
> autostart rm start stop status resolve import`. Plus `theme list|use|new|set|show`. Still to come: `output`, `discover`, `mcp` (milestones 5–7). The window reloads within a second when the CLI (or anyone) changes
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
agentdeck space list | add | set | rm | move
agentdeck pane  list <space> | add | set | rm | move
agentdeck profile list | set | rm
agentdeck theme list | use <name> | set <token>=<value>… | new <name> --from <name>
agentdeck start|stop|restart <space>[/<pane>]
agentdeck autostart <space>[/<pane>] on|off  see STARTUP.md for every startup option
agentdeck status [--json]
agentdeck output <space>/<pane> [--lines N]  last output of a running pane
agentdeck discover [--json]                  sessions found on this PC
agentdeck import <file>… [--write]
agentdeck mcp                                 run the MCP server on stdio
```

Examples:

```
agentdeck space add my-api --name "My API" --folder ~\code\api --color "#1565C0"
agentdeck pane add my-api dev --kind server --command "npm start" --autostart --ready-port 3000 --restart on-failure
agentdeck pane add my-api claude --agent claude --profile claude-work
agentdeck theme set accent=#FF7A1A radius.window=12 font.ui.size=14
```

## 3. MCP server

`agentdeck mcp` speaks the Model Context Protocol over stdio. Register it once, e.g. for
Claude Code:

```
claude mcp add agentdeck -- agentdeck mcp
```

| Tool | Does |
|---|---|
| `get_config` | full config (secret values redacted) |
| `list_spaces` | spaces with panes and live status |
| `upsert_space` / `delete_space` | create/update/remove a space |
| `upsert_pane` / `delete_pane` / `move_pane` | same for panes |
| `set_theme_tokens` / `use_theme` | change look |
| `start_pane` / `stop_pane` / `restart_pane` | process control |
| `start_space` / `stop_space` / `set_startup` | space control and startup options (STARTUP.md) |
| `pane_status` | running / exited (code) / ready |
| `read_pane_output` | last N lines of a pane |
| `discover_sessions` | Claude/Codex sessions + Ollama models on this PC |
| `validate` | check a proposed config without saving |

Safety rules built into the server:
- secrets (`env_from`, and env names that look like keys/tokens) are never returned;
- destructive tools (`delete_*`) require `confirm: true`;
- every write is validated and backed up, and reported back as a diff.
