# Dev helpers (Windows, PowerShell)

For testing the debug build without touching an installed AgentDeck.

| Script | Does |
|---|---|
| `start-test.ps1 [-DevHome dir] [-AppArgs ...]` | Starts `target\debug\agentdeck-app.exe` with its own `AGENTDECK_HOME` (default `%TEMP%\agentdeck-dev-home`); prints the pid |
| `stop-test.ps1 [-DevHome dir]` | Stops only programs under this repo's `target\` and their consoles; deletes `state\host.json`. Use before rebuilding, or to fake a reboot (then start again) |
| `shot.ps1 -ProcId N -Out file.png` | Captures that one window with `PrintWindow` (never the whole screen) |
| `click.ps1 -ProcId N -X x -Y y` | Clicks at window coordinates, only if the window is in front; otherwise refuses |
| `drag.ps1 -ProcId N -X1 -Y1 -X2 -Y2` | Drags from one point to another (the end may be outside the window), only if the window is in front |
| `close.ps1 -ProcId N` | Asks the window to close (WM_CLOSE), like the X button |

Run with `powershell -NoProfile -File tools\dev\<script>.ps1 ...`.

`demo/` is a ready sandbox with fake Claude and Codex panes for trying the bottom bar and
more: run `demo/demo.ps1`, follow `demo/GUIDE.md`.
