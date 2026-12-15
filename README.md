# AgentDeck

**One window for your terminals, coding agents and dev servers.**
Group them into spaces, configure everything visually, theme every pixel, and let an AI
configure it for you.

> **Status: milestone 7 — discovery of your sessions, MCP server for AI agents, terminals inside the window, visual editors, themes + CLI.** Spaces and panes live in
> `Documents\AgentDeck\agentdeck.toml`. The **AgentDeck window** lists your spaces, shows which
> panes are running (live), starts/stops them, **creates and edits spaces, panes and profiles in
> forms** (command or agent, folder picker, env, secrets, colors, every startup option, reorder,
> duplicate, delete), toggles autostart, has a Ctrl+K command palette,
> reloads by itself when the file changes, and handles app startup (autostart spaces, restore last
> session, launch with Windows, what to do on close). Panes open as colored Windows Terminal tabs,
> each run by a small supervisor (env, delay, dependencies, pre-start, restart with backoff).
> **Themes**: 5 built-in (midnight, daylight, ember, forest, high-contrast), your own as files that
> can `extends` another, a live theme editor (every color, font, corner, border, spacing, density,
> zoom, opacity) and `agentdeck theme …` in the CLI. **Terminals inside the window**: each pane
> opens as a tab of its space (ConPTY + alacritty_terminal, drawn with the theme), with keyboard,
> paste, selection/copy, scrollback, gentle stop (Ctrl+C, then force), and "ready when output
> matches". Panes can still open in Windows Terminal instead (`open_in`). **AI**: `agentdeck mcp` is an
> MCP server (`claude mcp add agentdeck -- agentdeck mcp`) with tools to read and change spaces,
> panes, startup, profiles and themes, start/stop, read a pane's output and open an editor for you.
> **Discover** finds your Claude Code sessions (every `~/.claude*` account), Codex sessions and
> Ollama models and adds them as panes in one click (`agentdeck discover`, MCP `discover_sessions`).
> Next: polish — tray icon, global hotkey, installer (milestone 8). See the [plan](docs/PLAN.md).

## Download

Windows x64: download **`AgentDeck-vX.Y.Z-Setup.exe`** from
[Releases](https://github.com/gerardogrimaldi/AgentDeck/releases/latest) and run it — per-user, no
admin rights; it adds shortcuts, the `agentdeck` command, and an entry in *Installed apps* to
uninstall. (A portable zip is there too.) The files aren't code-signed yet, so SmartScreen may ask
you to confirm (*More info → Run anyway*); each one has its SHA-256 next to it.

**Updates**: the window looks for a new release when it opens (once a day) and offers
*Install* → *Restart to update* in the status bar; or run `agentdeck update`. Downloads come only
from this repo's Releases and are checked against the published SHA-256 before installing.
Settings → Updates turns the check off or makes it install automatically.

## Quick start

```
agentdeck init                                   # creates Documents\AgentDeck
agentdeck import C:\path\to\old-launcher.bat     # preview; add --write to keep it
agentdeck space add web --name "Web" --folder ~\code\web --color "#1565C0"
agentdeck pane add web db  --command "docker compose up db" --ready-port 5432
agentdeck pane add web api --command "npm run dev" --depends-on db --autostart --restart on-failure
agentdeck pane add web ai  --agent claude --resume my-session
agentdeck set web/api startup.max_restarts=10 color=#ff8800
agentdeck start web                              # one WT window, one colored tab per pane
agentdeck status                                 # what is running
agentdeck stop web                               # stop it (supervisor first, then its programs)
agentdeck-app                                    # the window
```

Every command takes `--json`. Building: [docs/BUILDING.md](docs/BUILDING.md).

## Why

If your desktop is full of `.bat` files that each `cd` somewhere, set a few env vars and
resume a Claude Code / Codex session or start a server, AgentDeck replaces them with:

- **Spaces** — one per project, holding its consoles, agents and servers.
- **Visual configuration** — add and edit spaces and panes with forms, pickers and drag & drop.
- **Config in your Documents** — `Documents\AgentDeck\`, plain TOML, never lost on reinstall.
- **AI-configurable** — documented schema, a JSON CLI and an MCP server, so an agent can
  set it up ("add a space for project X with a vite server and a Claude agent").
- **Ultra-themeable** — every color, font, radius and spacing is a token; themes are files
  that hot-reload and can be edited live in the app.
- **Search everything** — Ctrl+K over spaces, panes, sessions and actions.
- **Discovery** — finds Claude Code / Codex sessions and Ollama models already on your PC.
- **Live status** — running, ready, idle, exited, failed.
- **Mega-configurable startup** — autostart spaces, agents and servers on app start (or not),
  launch with Windows, start order, dependencies, readiness checks, auto-restart with backoff.

## Docs

- [Plan & architecture](docs/PLAN.md)
- [Configuration format](docs/CONFIG.md)
- [AI interface (CLI + MCP)](docs/AI-INTERFACE.md)
- [Theming](docs/THEMING.md)
- [Startup & supervision](docs/STARTUP.md)
- [Building](docs/BUILDING.md)

## Platform

Windows first (Windows Terminal, ConPTY). Written in Rust; Linux/macOS later.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/) *(once our application is approved; until then the
release files are unsigned and each one has its SHA-256 published next to it)*.

- **Committers and reviewers:** [members of this repository](https://github.com/gerardogrimaldi/AgentDeck/graphs/contributors);
  changes from outside contributors are reviewed by a maintainer before merging.
- **Approvers:** [@gerardogrimaldi](https://github.com/gerardogrimaldi) approves every signing request.
- Releases are built from this repository by GitHub Actions on GitHub-hosted runners
  ([`release.yml`](.github/workflows/release.yml)); only those builds are signed.

### Privacy

AgentDeck does not collect or send any personal data. The only network requests it makes on its
own are to **api.github.com / github.com, to check for and download new versions of AgentDeck**
(Settings → Updates turns that off). Everything else — your spaces, settings and themes — stays in
`Documents\AgentDeck` on your PC. The programs you run inside AgentDeck (Claude Code, Codex, your
servers…) connect wherever they normally do; AgentDeck doesn't see or relay their traffic.

## License

MIT
