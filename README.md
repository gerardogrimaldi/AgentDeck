<p align="center"><img src="assets/icon-128.png" width="96" height="96" alt="AgentDeck icon"></p>

<h1 align="center">AgentDeck</h1>

AgentDeck is a Windows desktop application for organizing terminals, coding agents and
development servers into project workspaces. It replaces collections of ad-hoc launcher scripts
with a single, visually configurable window, a scriptable command-line interface and an MCP
server that allows AI agents to manage the configuration.

[Download](https://github.com/gerardogrimaldi/AgentDeck/releases/latest) ·
[Manual](docs/MANUAL.md) ([on the web](https://gerardogrimaldi.com/agentdeck/manual/)) ·
[Documentation](#documentation) ·
[Building from source](docs/BUILDING.md)

## Overview

Work is organized into **spaces**, one per project. Each space holds **panes**: shells, coding
agents such as Claude Code or Codex, and long-running processes such as development servers.
Panes run in embedded terminals inside the AgentDeck window and are supervised, so they can be
started in order, wait for dependencies, restart on failure and stop cleanly.

The configuration is a plain TOML file stored in `Documents\AgentDeck`, so it survives
reinstallation and can be versioned, edited by hand, edited from the application, or edited by
an AI agent.

## Features

**Workspaces and processes**
- Spaces grouping shells, agents and servers, each with its own folder, color and environment.
- Embedded terminals (ConPTY with `alacritty_terminal`) with scrollback, mouse selection,
  clipboard integration and mouse reporting for full-screen programs. Panes can alternatively
  open in Windows Terminal.
- In the consoles: Ctrl+click opens links and file paths, Ctrl+Shift+F finds in the
  scrollback, and a tab's right-click menu saves the output or types into several consoles
  at once.
- Browser tabs beside the consoles (Edge's engine, WebView2), with DevTools; agents open and
  drive them, or a headless Edge, through the MCP's `browser_*` tools and `agentdeck browser`.
- Claude Code panes keep their color in step with the session's `/color`, both ways.
- Consoles keep running when the window closes and come back in their tabs; after a reboot
  they open again, and Claude Code panes resume their session.
- An inbox in the top bar: every console, the ones waiting for you first, then working,
  quiet and ended; click one to jump to it.
- Tasks: a git worktree of a space's repo on its own branch, nested under the space with its
  changed lines and what its agent is doing; start one with **own copy** in the **+** menu,
  review, merge or discard it from its header. Two agents never edit the same files.
- Agents can drive other agents: `agentdeck console start | send | wait | read` (and the same
  as MCP tools) start a pane in the background, give it a task, wait for it and read the
  answer.
- Process supervision: start order, dependencies, readiness checks (port, output pattern or
  delay), pre-start commands, and automatic restart with backoff.
- Live status for every pane: running, ready, idle, exited or failed.

**Configuration**
- Visual editors for spaces, panes and Claude Code profiles, including environment variables,
  secrets, colors and all startup options.
- Import of existing `.bat` launchers.
- Discovery of local Claude Code and Codex sessions and Ollama models, which can be added as
  panes in one step.
- Startup control: autostart individual spaces and panes, restore the previous session, and
  launch with Windows.

**Appearance**
- Fully themeable: every color, font, corner radius, border, spacing and density value is a
  token. Themes are files that reload automatically and can extend one another.
- Built-in themes: midnight (default), daylight, ember, forest, neon and high-contrast.
- Live theme editor, and terminal font size configurable per space or per pane.

**Automation**
- A command-line interface covering every operation, with `--json` output on every command.
- An MCP server (`agentdeck mcp`) exposing tools to read and modify spaces, panes, profiles,
  startup settings and themes, to start and stop panes, and to read pane output.
- A documented configuration schema.

**Operations**
- Per-user installer without administrator rights, with a standard uninstall entry.
- Automatic updates from GitHub Releases, verified against published SHA-256 checksums.
- Single-instance window, rotating log file and a built-in diagnostics report.

## Installation

Requirements: Windows 10 or 11, x64.

**With one command.** Paste this in PowerShell:

```powershell
irm https://raw.githubusercontent.com/gerardogrimaldi/AgentDeck/main/install.ps1 | iex
```

It downloads the setup from the latest release, checks its SHA-256 checksum and installs it for
your user, with no window and no administrator rights. The script is
[install.ps1](install.ps1) if you want to read it first.

**By hand.**

1. Download `AgentDeck-vX.Y.Z-Setup.exe` from the
   [latest release](https://github.com/gerardogrimaldi/AgentDeck/releases/latest).
2. Run the installer. It installs per user, adds Start menu and desktop shortcuts, adds the
   `agentdeck` command to `PATH` and registers an entry under *Installed apps*.

A portable zip archive is also published with each release. Every release file is accompanied by
its SHA-256 checksum. Until code signing is in place (see [Code signing policy](#code-signing-policy)),
Windows SmartScreen may ask for confirmation on first run.

The installer also supports unattended installation:

```
AgentDeck-vX.Y.Z-Setup.exe --silent [--dir <path>] [--no-desktop] [--no-start-menu] [--no-path] [--at-login]
```

### Updates

AgentDeck checks for a new release once a day when the window opens and offers to install it
from the status bar. Updates can also be applied with `agentdeck update`. Downloads are taken
only from this repository's releases and are verified before installation. Both the check and
automatic installation can be configured under Settings > Updates.

## Getting started

Open AgentDeck and create a space from the sidebar, or use the command line:

```
agentdeck init
agentdeck space add web --name "Web" --folder ~\code\web --color "#1565C0"
agentdeck pane add web db  --command "docker compose up db" --ready-port 5432
agentdeck pane add web api --command "npm run dev" --depends-on db --autostart --restart on-failure
agentdeck pane add web ai  --agent claude
agentdeck start web
agentdeck status
agentdeck stop web
```

Existing launcher scripts can be imported:

```
agentdeck import C:\path\to\launcher.bat           # preview
agentdeck import C:\path\to\launcher.bat --write   # save to the configuration
```

When the AgentDeck window is running, `start` and `stop` are routed through it so the panes open
as tabs in the window.

## AI integration

AgentDeck can be configured by any MCP-capable agent. The Claude Code, Codex and Ollama-Claude
panes AgentDeck starts get its MCP server (and a note on the consoles and repos of their space)
by themselves. For an agent started elsewhere, e.g. Claude Code:

```
claude mcp add agentdeck -- agentdeck mcp
```

The agent can then perform requests such as "add a space for this project with a Vite server and
a Claude agent", read and restart the space's consoles, and work in its git repos as the space's
identity. Agents that do not support MCP can use the CLI with `--json`. See
[AI interface](docs/AI-INTERFACE.md).

## Documentation

| Document | Contents |
| --- | --- |
| [Manual](docs/MANUAL.md) | How to use AgentDeck: tabs, consoles, inbox, tasks, shortcuts, settings (F1 in the app) |
| [Configuration](docs/CONFIG.md) | File format, spaces, panes, profiles and settings |
| [Startup and supervision](docs/STARTUP.md) | Autostart, ordering, readiness and restart policies |
| [Theming](docs/THEMING.md) | Theme tokens, built-in themes and custom themes |
| [AI interface](docs/AI-INTERFACE.md) | CLI reference and MCP tools |
| [Architecture](docs/PLAN.md) | Design and project structure |
| [Installer](docs/INSTALLER.md) | Command-line options and exit codes of the setup |
| [Microsoft Store](docs/MSIX.md) | The MSIX package and how the Store version differs |
| [Building](docs/BUILDING.md) | Toolchain, builds, installer and release process |

Release notes for each version are in [docs/releases](docs/releases).

## Troubleshooting

Diagnostics in the sidebar gear menu (or `agentdeck doctor`) checks that the installation is complete, that the
programs required by your panes are available on `PATH`, that pane folders and profiles exist, and
reports recent errors. The log file is located at `Documents\AgentDeck\logs\agentdeck.log`.

## Platform support

AgentDeck is made for Windows. **Linux** (x86-64, Ubuntu 22.04 or newer and others of its age)
is experimental: download `AgentDeck-linux-x64.tar.gz` from the
[latest release](https://github.com/gerardogrimaldi/AgentDeck/releases/latest) and follow the
[install notes](packaging/linux/INSTALL.md), which also list what differs from Windows. macOS
compiles and passes its tests but has no download yet.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/). Signing is pending approval of the application;
until then, release files are unsigned and each is published with its SHA-256 checksum.

- Committers and reviewers: [members of this repository](https://github.com/gerardogrimaldi/AgentDeck/graphs/contributors).
  Contributions from outside contributors are reviewed by a maintainer before merging.
- Approvers: [gerardogrimaldi](https://github.com/gerardogrimaldi) approves every signing request.
- Releases are built from this repository by GitHub Actions on GitHub-hosted runners
  ([release.yml](.github/workflows/release.yml)). Only those builds are signed.

## Privacy

AgentDeck does not collect personal data and sends nothing to its maintainer. On its own it
contacts api.github.com and github.com, to check for and download new versions of AgentDeck;
this can be disabled under Settings > Updates.

The phone page is off until you turn it on. It shows your consoles to the phones you pair and
takes what they type, over your local network or Tailscale (or, only if you also turn that on, a
public Tailscale Funnel address). Its notifications go through your phone's push service, such as
Apple's or Google's.

Spaces, settings and themes are stored locally in `Documents\AgentDeck`. Programs run inside
AgentDeck connect to their own services as usual; AgentDeck does not inspect or relay their
traffic.

## License

Released under the [MIT License](LICENSE).

The Git view's diff, history graph layout and three-way merge come from
[RSCode](https://github.com/rokartur/rscode)'s Rust port of Visual Studio Code's own (Apache-2.0;
VS Code's is MIT): the diff algorithm is copied in `crates/vscode-diff` (see its `NOTICE`), the
graph layout and merge are ported in `crates/agentdeck-core/src/gitview.rs` and `merge3.rs`.
