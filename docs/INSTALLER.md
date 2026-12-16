# Installer

`AgentDeck-vX.Y.Z-Setup.exe` installs AgentDeck for the current user, without administrator rights.
Running it again installs over the existing copy (upgrade or repair); the configuration in
`Documents\AgentDeck` is kept.

## Download

- Always the latest version: https://github.com/gerardogrimaldi/AgentDeck/releases/latest/download/AgentDeck-Setup.exe
- A specific version: `https://github.com/gerardogrimaldi/AgentDeck/releases/download/vX.Y.Z/AgentDeck-vX.Y.Z-Setup.exe`

Each file has its SHA-256 next to it (`.sha256`).

## Command line

| Option | Meaning |
| --- | --- |
| `--silent` | No window. Installs with the defaults below and exits. |
| `--dir <path>` | Install folder (default: `%LOCALAPPDATA%\Programs\AgentDeck`, or the current install). |
| `--no-desktop` | No desktop shortcut. |
| `--no-start-menu` | No Start menu shortcut. |
| `--no-path` | Don't add the `agentdeck` command to the user's `PATH`. |
| `--at-login` | Start AgentDeck when the user signs in. |
| `--open` | Open AgentDeck when done. |
| `--uninstall` | Remove AgentDeck (with `--silent`: no window). |
| `--delete-settings` | With `--uninstall`: also delete `Documents\AgentDeck`. |

## Exit codes (silent mode)

| Code | Meaning |
| --- | --- |
| `0` | Success. Also returned when AgentDeck was already installed (it is updated in place). |
| `1` | Failure (any other error, for example a file that could not be written). The reason is printed on standard error. |
| `112` | Not enough disk space. |
| `1618` | Another AgentDeck setup is already running. Wait for it to finish and run again. |

The installer never needs a restart and makes no network connections.
