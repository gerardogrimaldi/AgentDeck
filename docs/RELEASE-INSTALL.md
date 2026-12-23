# Installing AgentDeck (Windows)

Easiest: run **AgentDeck-vX.Y.Z-Setup.exe** from the release page instead of this zip.
This zip is the portable version:

1. Unzip this folder anywhere, for example `%LOCALAPPDATA%\Programs\AgentDeck`.
2. Keep `agentdeck.exe` and `agentdeck-app.exe` **in the same folder** — the window uses the CLI
   to run each pane.
3. Optional: add that folder to your PATH so `agentdeck` works in any terminal
   (Settings → System → About → Advanced system settings → Environment Variables → Path).
4. Run `agentdeck-app.exe`. Your configuration is created in `Documents\AgentDeck\`.

Windows may warn that the app is from an unknown publisher (it isn't code-signed yet):
choose *More info → Run anyway*.

## First steps

- **+ New space**, then **+ Add pane** in its ⋯ menu — or **⋯ → Discover sessions** to add your
  existing Claude Code / Codex sessions in one click.
- Old `.bat` launchers: `agentdeck import C:\path\to\launcher.bat --write`.
- AI agents: the agent panes AgentDeck starts get its tools by themselves; for others,
  `claude mcp add agentdeck -- <folder>\agentdeck.exe mcp`.

Docs: https://github.com/gerardogrimaldi/AgentDeck
