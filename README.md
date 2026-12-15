# AgentDeck

**One window for your terminals, coding agents and dev servers.**
Group them into spaces, configure everything visually, theme every pixel, and let an AI
configure it for you.

> **Status: planning.** Nothing is built yet. See the [plan](docs/PLAN.md).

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

## Platform

Windows first (Windows Terminal, ConPTY). Written in Rust; Linux/macOS later.

## License

MIT
