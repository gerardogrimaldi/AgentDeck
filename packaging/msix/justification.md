# unvirtualizedResources: justification for the Store submission

Paste the text below into Partner Center > the submission > Submission options > the restricted
capabilities justification box.

---

AgentDeck is a launcher for developer terminals: it runs the user's own shells, Node.js/npm,
Git, the GitHub CLI and AI coding agents (Claude Code, Codex) in tabs, and opens files in the
user's code editor. Every process it starts is a tool the user installed and would otherwise run
from Windows Terminal.

Scope. This version no longer turns file-system virtualization off. It uses targeted exclusions
(virtualization:ExcludedDirectories) for these AppData folders only, each owned by a developer
tool that AgentDeck launches:

- %APPDATA%\npm, %LOCALAPPDATA%\npm-cache, %LOCALAPPDATA%\pnpm, %LOCALAPPDATA%\Yarn,
  %APPDATA%\nvm: Node.js global packages, their commands and download caches. Claude Code and
  Codex are installed with `npm install -g`, which writes to %APPDATA%\npm.
- %APPDATA%\GitHub CLI: the GitHub CLI's login and settings (`gh auth login`).
- %APPDATA%\Python, %LOCALAPPDATA%\pip, %LOCALAPPDATA%\uv: Python user packages and caches.
- %APPDATA%\Microsoft\Windows\PowerShell: PowerShell command history and user modules.
- %APPDATA%\Code, %APPDATA%\Cursor, %APPDATA%\Windsurf, %APPDATA%\Zed: settings and extensions
  of the code editors AgentDeck opens files in.

Registry write virtualization stays on: AgentDeck needs no unvirtualized registry writes (launch
at startup uses the package's StartupTask; updates come from the Store). All other AppData
locations stay virtualized.

Why virtualization breaks these tools. With virtualization, a write from inside the package goes
to a private copy. A user who runs `npm install -g` or `gh auth login` in an AgentDeck terminal
would get a package installed, or a login saved, that no other terminal can see, and the copy
outside AgentDeck would silently go stale. Editors opened from AgentDeck would keep a second set
of settings and extensions. The exclusions keep exactly these tool folders shared.

Alternatives considered. We first requested virtualization off entirely; this submission replaces
that with the targeted exclusions above, the narrowest option the platform offers. Leaving these
folders virtualized makes the tools behave differently inside and outside AgentDeck, as
described above.

Security. AgentDeck writes nothing to these folders itself; only the tools the user runs do,
with the same rights they have in any terminal. AgentDeck runs no code it downloads, and never
modifies these tools' configuration or credentials. The folders contain no AgentDeck data.
Source code: https://github.com/gerardogrimaldi/AgentDeck (the manifest is in
packaging/msix/AppxManifest.xml).
