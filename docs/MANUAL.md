# AgentDeck manual

AgentDeck keeps your terminals, coding agents and dev servers together, one **space** per
project. This manual covers everything you can do in the window; the command line and the
MCP server for agents are at the end. Inside AgentDeck press **F1** (or the **?** in the top
bar) to read it, and **Ctrl+K** finds any section by name.

It describes AgentDeck on Windows. There is also an experimental Linux version: see
*AgentDeck on Linux* for how to get it and what differs there.

## Getting started

1. **Make a space.** Click **+** next to *Spaces* in the sidebar. Give it a name, the
   project's folder and a color.
2. **Add panes.** A pane is one program: a shell, an agent (Claude Code, Codex, Claude with
   an Ollama model) or a server such as `npm run dev`. In the space, click **+** at the end of the tabs. **New pane…** (first) opens the full form, which begins with a **Start from** list (Claude Code, Terminal, SSH, Codex, Dev server and your own entries) that fills it in for you. **Temporary terminal** opens a shell in the space's folder and **Temporary browser** a web page: neither is saved, and both are gone once closed. Under *New agent* are the agents installed on this PC (Claude Code, Codex, Gemini CLI, Aider and others): a click makes a pane and starts it, and **own copy** beside it opens **New task** with that agent picked (see *Tasks*). Then the **SSH** box (type `user@host`, or a name from your ssh config, and press Enter or *Connect*). **Settings → The + menu** adds your own after them: a name, what it makes (a terminal, Claude Code, Codex, a command, or an SSH machine), an icon, and the command or machine. They are `[[settings.quick_add]]` in the config (see CONFIG.md). An empty space also offers start cards on its page (Claude Code, Codex, Shell, Dev server): each opens the form already filled in.
3. **Start it.** **Start** at the top of the space starts every pane in order; **▶** on a
   pane's card starts just that one. Each running pane gets a tab with its console.
4. **Come back to it.** Spaces and panes are saved in `Documents\AgentDeck\agentdeck.toml`
   (on Linux `~/.config/agentdeck/agentdeck.toml`), so they survive reinstalling. Already have `.bat` launchers? Drop them on the window to
   import them.

## AgentDeck on Linux

The Linux version is **experimental**, for 64-bit (x86-64) desktops: Ubuntu 22.04 or newer and
others of its age. It has been tried in containers and on build machines, not yet on many real
desktops.

1. Download `AgentDeck-linux-x64.tar.gz` from the
   [latest release](https://github.com/gerardogrimaldi/AgentDeck/releases/latest) and unpack it.
2. Install what it needs (Ubuntu, Debian and their relatives):

       sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0 libxkbcommon-x11-0 libgl1 libegl1 \
         libx11-xcb1 libxcursor1 libxi6 libxrandr2 git

3. In the unpacked folder run `./install.sh` (no sudo). The programs go to `~/.local/bin`, and
   AgentDeck appears in your applications menu.

**To update**, press **Update** next to the gear when it shows (or run `agentdeck update`), then
restart AgentDeck (the window offers **Restart to update**, also after an update made in a
terminal). It downloads the release, checks its SHA-256 and replaces the two programs.
Versions before 0.1.92 can't do this: download the newer file and run its `install.sh`. **To remove it**, run `./install.sh --uninstall`; your spaces and settings stay.

What differs from Windows:

- AgentDeck's folder is `~/.config/agentdeck` (not `Documents\AgentDeck`).
- A browser tab can't be pulled out into its own window, and agents can't drive the tabs in the
  window (they use a headless Chrome or Chromium, if one is installed).
- On Wayland desktops there's no show/hide hotkey, and AgentDeck runs through XWayland.
- On GNOME, the tray icon needs the AppIndicator extension.
- **Sign in** opens your desktop's terminal (`$TERMINAL`, GNOME Terminal, Konsole, kitty and
  others).
- Secrets come from the desktop keyring, through `secret-tool` (package `libsecret-tools`).
  Notifications use `notify-send` (package `libnotify-bin`).
- A theme that follows light or dark mode reads the desktop's `color-scheme` setting.
- `import` reads Windows launchers (`.bat`, `.cmd`, `.ps1`), not shell scripts.
- With NVIDIA's driver, AgentDeck sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` so browser tabs
  aren't black, and consoles inherit it.

## When a console stops with an error

AgentDeck keeps a report of it, so the reason can be looked for after you restart: the exit code,
the free memory, the last lines of AgentDeck's log, what the console showed last, and whether its
program ended by itself or was ended from outside. **Open report**, next to *Restart*, shows it.
The reports are in `logs/stops` of the config folder (the newest 30), on this PC only.

Claude Code may show nothing about why it stopped. **Settings → Claude Code writes a debug log**
(off by default) makes it record what it was doing, in `logs/claude` (the newest 10). Those logs can
hold parts of your conversations.

## Setting up your agents

On a PC with no coding agent, AgentDeck opens **Set up your agents** the first time it starts. It
is also under **Settings → AI accounts → Set up agents…**, in Diagnostics, and opens when you start a pane whose agent isn't
installed (a pane that runs over SSH, in WSL or in Docker uses the agent installed there). It offers Claude Code, Codex CLI, Antigravity CLI, GitHub Copilot CLI, OpenCode,
Gemini CLI and Ollama (local models).

- **Install** runs a command the maker documents (shown under the name) in a console inside the
  card. Where there is more than one way (the maker's installer, winget, npm, Homebrew), pick it
  from the list; only the ones your PC can run are listed. When it ends, AgentDeck restarts, and
  your consoles keep running. If you are editing something then, it waits for you to press
  **Restart now**. If the install failed, the card comes back and says so.
- **Sign in** lists the ways in: your account, API billing, a device code, or another account for
  a work and personal login. You sign in yourself; AgentDeck never sees your password.

Antigravity, Gemini, Copilot and OpenCode panes are made as custom agents (their program as the
pane's command).

## Spaces and panes

- **In a narrow window** the sidebar folds to a strip by itself. The button at the top (or Ctrl+B)
  opens it over the content; picking something, Esc or a click elsewhere closes it again.
- **The sidebar** lists your spaces. Click one to open it; drag to reorder; right-click one for
  *New task…* (and to hide or show its tasks). Its **⋯**, at the top of the space, has *Edit
  space*, *+ Add pane*, *New task…* and what starts on its own. A number beside a space is how many of
  its panes are running; an orange dot means one of them needs you.
- **Git at a glance.** When a space's folder is a git repo, its header shows the branch and
  the work not committed yet (`main · 3 changed +40 −2`); the sidebar's tooltip says it too.
- **The Overview tab** shows a card per pane: what it runs, its state (running, ready, idle,
  ended, failed), and ▶ / ■ to start or stop it. **⋯** on a card edits, duplicates or
  removes the pane. **>_** shows its terminal (or starts the pane first); a double click on
  the card does the same when it has one. For a pane on this PC, **📁** opens its folder and
  **+_** opens a temporary terminal there: a tab of the space that is not saved, ends when
  you close its tab, and closes with AgentDeck.
- **Editing.** *Edit space* and *Edit pane* open a form with every option: folder, color,
  icon, environment variables, secrets, the agent and its account (profile), and the
  startup options below.
  The **⋯** menu on a pane's card also has *Duplicate* and **Delete pane…**, which asks before
  it removes the pane from the space (a running one is stopped and its tab closed; the pane's
  folder and files are not touched, and panes that waited for it stop waiting).
- **AI accounts.** **Settings → AI accounts…** lists every Claude and Codex login of this PC
  with who is signed in (the email only) and which panes run on it now: this PC's own login, the
  `.claude-…` and `.codex-…` folders of your home folder, and the folders your panes set.
  **Save name** makes one an account ("work", "personal"; kept in lowercase, spaces
  as `-`); **Sign in** opens a terminal to log
  in (in Claude, type `/login`); **Add and sign in** makes a new login; **Remove** takes it out
  of AgentDeck and leaves its folder. The first time AgentDeck finds logins without a name, it
  asks what to call each one, **This PC's login** too. It looks in the usual folders, the
  `.claude-…` and `.codex-…` folders of your home folder and the ones your panes use, and reads
  only the email. When it can't tell who one is, **Check** opens a terminal on that login (in
  Claude, type `/status`); one it missed, **Add a folder…**. The other AI tools (GitHub Copilot,
  Gemini, Antigravity, OpenCode, Ollama, and others such as Aider, Cursor CLI or LM Studio) are listed as installed or not, with **Set up agents…**;
  switching accounts is for Claude and Codex. Under **New account** you pick the tool: Claude
  and Codex take a name (**Add and sign in**); the others have one account each, with
  **Install** or **Sign in**.
- **Accounts per space.** *Edit space → Accounts* sets who the space works as. **Agent account**
  lists the logins by name and email; all the space's panes use it, so one space can run your
  work Claude and another your personal one. A pane can choose its own (*Edit pane → Account*),
  and a login folder set on the pane itself wins until you pick from that list. When you save a
  different account for a running agent, AgentDeck asks to restart it: **Keep the conversation**
  (Claude: it is copied to the new account, which then sees all of it; Claude itself then asks,
  and you choose **Copy to … and continue**) or **Start a new one**.
  **Git account** says who the space commits and pushes as. **This PC's git** (the default, shown
  with the email it commits with here) follows your own git settings; below it are your saved
  accounts, **Custom…** (type the name, email, SSH key and GitHub login folder) and **Git
  accounts…**. With an account or a custom one, every commit and push from the space come from that identity (the key file and the `gh` login stay where they are; nothing secret is
  saved in the config). A task (worktree) of the space uses the same ones. Panes over SSH, WSL or
  Docker don't get them. **Open config folder**, at the bottom of Settings, shows where the config
  and logs are. **Git accounts…** opens the ones that commit and push. The space header and the
  bottom bar show the account the space or
  pane runs as ("work · me@example.com"). If the space has a GitHub login folder and its repo
  belongs to a different GitHub owner, the header says "other account's repo" (an organization you
  belong to looks the same, so it is a hint). **New task** lets you pick the account for that task
  (`agentdeck task new … --account <name>`).
- **Startup options** (per pane): start automatically, wait for another pane first, wait
  until it is ready (a port answers, a line appears in its output, or a delay passes), run a
  command before it, and restart it when it crashes (with a growing wait between tries).
- **Where a pane runs.** *Edit pane → Where → Runs on*: this PC, another machine over
  **SSH**, a **WSL** Linux, or a running **Docker** container (its programs run inside it
  with `docker exec`; start the container first). *Discover → SSH / WSL / Docker* lists
  them, ready to add.
- **Machines.** The small screen beside *Spaces +* (or **Ctrl+K**, *Machines…*) keeps the other
  computers you connect to: a VPS, a box at home. *Add machine*: pick a host from your ssh config
  or type `user@host`, and optionally a name, port, key file and start folder. No passwords are
  saved; ssh signs in as it does in a terminal. *Test* tries it without asking you anything.
  - **Terminal** opens a console there, in a space named after the machine (also
    *Ctrl+K → Terminal on …*).
  - **Sessions** lists what already runs in `tmux` there, and **Attach** opens one of them. When
    that session ends, its console ends: nothing new is started in its place.
  - **Keep consoles running there** puts its consoles in `tmux`, so a dropped connection loses
    the link, not the work (next entry).
  - A new host or a password: open a terminal and answer ssh there; *Test* and *Sessions* never
    ask, so they need a key or an ssh agent.
  - **Edit** changes every pane on the machine. **Remove** only forgets it: its panes keep their
    connection, and what runs on the server keeps running.
- **SSH panes that survive a dropped connection.** For an SSH pane, *Survive drops* runs it inside
  `tmux` on the server (tmux must be installed there). If the connection drops, a laptop sleeps or
  the Wi-Fi changes, the program keeps running on the server and AgentDeck reconnects by itself and
  attaches to the same session (it keeps trying for as long as it takes; `⋯` on the card or Stop
  ends it). Stop and closing its tab only disconnect: the program carries on there, and no Ctrl+C
  is sent to it. Ending the program on the server ends the pane. Scrollback is tmux's (Ctrl+B then `[`).
  From the command line: `agentdeck set web/box remote.persist=true`. While it is reconnecting
  (port forwards too) its card and the bottom bar say **reconnecting** in yellow, its tab's dot
  turns yellow and its space in the sidebar gets a yellow ring, until the connection has held for
  a few seconds.
- **Port forwards.** *Edit space → Port forwards* keeps a port of this PC pointed at a port on
  another machine over ssh: the dev server of a VPS as `localhost:5173` here. Each row is the ssh
  host (`user@host` or a name from your ssh config), the local port and what it reaches
  (`host:port`, or just the port for `localhost` on the server). A forward is a small pane
  (`fwd-5173`) that starts with the space, starts again when the connection drops (it notices a dead
  link within about a minute) and shows as ready when the local port answers. From the command
  line: `agentdeck forward add web --ssh dev@vps --local 5173`, `forward list`, `forward rm web 5173`.
  It uses the `ssh` that comes with Windows; if the key has a passphrase, type it in the pane.
- **Templates.** *New space → Start from* offers a template: **Node project** (dev server, test
  watcher, Claude Code, shell), **Python project**, **Rust project**, **Two agents** (Claude Code
  and Codex), or one of your own. Its panes come with the space; you set the name and folder.
  *Edit space → Save as template* keeps a space (without anything personal) as one of your own
  (they live in `Documents\AgentDeck\templates`, one file each).
- **Sharing a space as a file.** *Edit space → Share this space…* writes the space as a file to give
  to someone, or to carry to another PC. Left out: secrets (`env_from`, and variables named like a
  key, token or password), Claude / Codex session ids, the git identity and SSH key, the link to a
  git worktree, and your user folder (written as `~`). Profiles stay as empty names to fill in on the
  other side. It says what it left out. Drop the file on the AgentDeck window, or run
  `agentdeck space import <file>`, and it is added (a taken id gets -2, -3…). Check its folder and
  its profiles before you use it. The same from the command line: `agentdeck space export <id>`.
- **Finding sessions.** *Discover* (in Ctrl+K) lists the Claude Code and Codex sessions and
  Ollama models on this PC, newest first; add one as a pane in one click and it resumes in
  its folder.
  A pane of a space with an account can still use this computer's own login (Edit pane).
  After **Not now** the account tag says **after restart**: the console is still
  on the old one.

**Agents, MCP servers and skills.** At the bottom of the sidebar, for the selected space: its
agents and how each is doing (working, idle, needs you; click one to go there), and the MCP
servers and skills they are set up with, grouped by where they come from. It reads the files
Claude Code and Codex read, names only, and shows what an agent *can* use, not what it is using
at that moment.
- **Find** one with the small magnifier at the end of the *In this space* line (Esc closes it). The ones used most in the last 30 days come first, with how
  often; a server waiting for a login says *sign in*.
- **Click a skill** to type it (`/name`) in the space's Claude console: add your request and press
  Enter yourself. A server that needs a login types `/mcp` the same way.
- **Right-click** to switch one off (or on) for the project, copy a skill to your other Claude
  login, or open its folder. Switching off writes the project's `.claude/settings.local.json`,
  so it holds for every agent started in that folder, from the next start. A single claude.ai
  connector or plugin server is switched in Claude's own `/mcp` screen. Drag the line above it to give it, or the spaces, more room (double-click the
line to reset); AgentDeck remembers where you left it. To hide the section, switch off *Show the
space's agents, MCP servers and skills in the sidebar* in Settings → Consoles.

## Tabs

- Every running pane has a **tab**. Click to show it, **×** or a **middle click** to close it (a running program
  gets Ctrl+C first, an agent a second one a moment later; until it ends, the tab says
  *closing…* with a spinner and its console is greyed out; after the pane's stop timeout,
  10 seconds unless set, it is closed anyway. A plain terminal tab closes at once). **Drag** a tab to reorder it, or drop it on the console to show two
  side by side (*Split view*, below).
- **A pane's icon** follows what it runs; `⋯` → *Edit pane* → *Icon* picks another (or
  `agentdeck set web/tests icon=check`).
- **Split view** shows up to four consoles of a space together: drop a tab on a side of the
  console in front, or use `⋯` → *Split right with* / *Split down with*. Each has a bar with its
  logo and name and a button that shows it alone (and brings the split back). **Drag** a
  console by that bar onto a side of another to move it. **Drag** a divider
  to give one side more room; double-click it to even them out.
- **Ctrl+Tab / Ctrl+Shift+Tab** go to the next / previous tab; **Ctrl+Shift+PageUp /
  PageDown** move the tab you are on.
- **Closed a tab by mistake?** **Ctrl+Shift+T** (or your own keys) opens the last one you closed again: a
  browser tab at the page it showed, a console started again. Press it again for the one before.
  Inside a web page the keys go to the page, so click outside it first.
- **Too many tabs?** The ones that don't fit fade out at the edge with a count (*‹ 3*,
  *5 ›*). Scroll the tabs with the **mouse wheel**, or click the count.
- **On an agent's tab** a small spinner means it is working; a check means it finished
  (orange until you look). An orange dot means it needs you.
- **Right-click a tab** for: *Find…*, *Save output…*, *Rename…*, *Restart*, *Close other
  tabs*, *Open in its own window*, *Move to space*, and typing into several consoles at once.
  **Its own window** puts that console in a window of its own (a normal window: put it on another
  monitor, resize it); the tab says so and has *Bring it back to this tab*, and closing the window
  does the same. **Dragging a tab out of the window** and letting go does it too: the window
  opens where you let go. Browser tabs do all of this too: drag one along the bar to put it among
  the consoles, or out of the window to give its page a window of its own (the page moves as it
  is, no reload). **Move to space** moves the pane to another space (a running one is stopped and
  started again there; what it waited for stays behind; `agentdeck pane move <space>/<pane> <to>`).

## Browser tabs

A space can show web pages beside its consoles. **+ → Temporary browser** opens a tab that is
not saved: it is gone once you close it or AgentDeck. To keep one, use **+ → New pane…** and
pick the kind *browser*: it is saved in the config like any pane (it shows on the Overview,
starts with the space if set to, and the address you type is kept as its page).
Edit it like a pane (kind *browser*, its *Page*). Type an address (or words
to search) in its bar; **←**, **→** and **⟳** go back, forward and reload; **DevTools** opens the
page's DevTools; **Open in browser** opens it in your own browser. The button at the start of the address (a padlock on a secure page, a warning sign on one that isn't) shows the site: whether the connection is secure, its address to copy, and *Clear this site's cookies and data*. A link that opens a new window opens a new
tab. Browser panes come back after a restart.

The page is Microsoft Edge's engine (WebView2, part of Windows) with its own profile: sign in to
a site once and every browser tab is signed in; your own Edge and its logins are never used.
While a menu or a dialog of AgentDeck is over the page, the page steps aside.

**Agents use it too** (see *Agents driving agents*): they open tabs in your spaces to show you
a page or test the app they are building, and drive them like a person (read, click, type,
pictures, the console and the network), also while you look at another tab.

## Consoles

A console that can't be used just now says so. It is grayed, its middle says what is happening
(with a spinner while AgentDeck reconnects it or starts it again), and a bar at the bottom shows
the problem, with **Restart** (or **Start** for a server) and **Close** (**Cancel** while it is
restarting). Its tab shows a spinner or a dot, with the icon faded.

- **Copy and paste.** Select with the mouse; **Ctrl+C** copies the selection (with nothing
  selected it stops the program, as usual). **Ctrl+V** pastes; right-click pastes too.
  While a full-screen program uses the mouse, hold **Shift** to select.
- **Pictures for Claude Code.** Copy a screenshot (Win+Shift+S) and press **Ctrl+V** or
  **Alt+V** in a Claude console.
- **Links and files.** **Ctrl+click** a web link to open it (a browser's own page, like
  `chrome://settings`, is copied instead: paste it in the address bar), or a file path
  (`src/main.rs:42`, also a full path with spaces, even wrapped onto the next line) to open
  the file: code and text in your editor (Settings → Editor: VS Code, Cursor, Zed…) at that
  line when it's installed; a **picture** asks where: **Open in a tab** (inside AgentDeck, in a
  tab of that space, gone when closed), **Open with its app** (Photos…) or **Show in folder**
  (*Always do this for pictures* skips the question; Settings → Consoles changes it); PDFs, media
  and Office files open with their own Windows app, like a double-click in Explorer. A path the
  program cut onto the next line (Codex and Claude Code wrap their own lines) still opens, and so
  does a relative one with spaces, as agents print them (`My Game (v2)/art/logo.png`, from the
  console's folder). A program or shortcut (`.exe`, `.lnk`…)
  is never run from a click: it's shown selected in its folder. A **script** (`.bat`, `.cmd`,
  `.ps1`…) asks first, in a box: **Run it** (in a window of its own, in its folder, as a
  double-click in Explorer), **Open in editor** or **Show in folder**. *Don't ask again for scripts
  in this folder* makes Ctrl+click run that folder's scripts straight away; Settings → Consoles
  lists those folders (Remove takes one off) and can make every script open in the editor, show
  in its folder or run instead of asking.
- **Selecting text.** Drag to select (it's copied when you let go); double-click selects a word,
  triple-click a line. When a program takes the mouse (Claude Code, full-screen apps), a drag goes
  to the program and the pointer stays an arrow: hold **Shift** to select there.
- **Closing a tab.** **×** on a running console sends Ctrl+C, a second one a second later
  (agents and many tools want two; a batch file's *Terminate batch job (Y/N)?* gets its Y), and
  closes it after 3 seconds if it's still running (a pane's own stop timeout, when set, wins).
  **Close now** on the *Closing…* veil doesn't wait.
- **Find.** **Ctrl+Shift+F** searches everything the console printed. **Enter** goes to
  older matches, **Shift+Enter** to newer ones, **Esc** closes it.
- **Text size.** **Ctrl+=** bigger, **Ctrl+−** smaller, **Ctrl+0** back to normal, or
  **Ctrl + mouse wheel** (can be turned off in Settings → Consoles). The size of each space
  or pane can also be set for good in its editor.
- **Drop a file** on a console to type its path.
- **Save the output** of a console to a file: right-click its tab → *Save output…*.
- **Ask several agents:** "Ask several agents…" in Ctrl+K opens a box for one prompt and a list of
  the agents that are running (the ones of the space in front are ticked). *Send* types the prompt
  into each, as its own message with Enter, and puts up to four of them side by side in a split so
  you can compare the answers.
- **Type into several consoles at once:** right-click a tab → *Type into all consoles of
  this space* (or pick consoles one by one). A banner says so while it is on.
- **Claude Code colors.** A Claude pane's color and the session's `/color` follow each
  other: change one and the other changes too.

## The bottom bar

The bar under the consoles tells you about the tab in front and about this PC:

In a narrow window the account goes first, then the cost chip, then the PC's CPU and memory.

- **The tab:** its icon, name and what it is doing (working, done, quiet, needs you). For a
  Claude or Codex console also its model, what the session cost (or its tokens), the
  **agent meter**. The cost chip shows what this session cost or
  what all agents cost today; **click** it to roll to the other (it stays your choice).
  **Hover** it for **Spending**: every agent console with its
  model, tokens and cost, and today's total.
  Local models (Ollama) cost nothing. Tokens are counted as Codex counts them, for Claude too:
  what the model read fresh plus what it wrote, not the context read again from the cache with
  every request (the cost does include those cache reads, at their price).
- **The agent meter** shows one thing at a time: the plan's **5-hour window** (the default),
  its **week**, or the **context** (how full the model's memory is). **Click** it and it rolls
  up to the next one, which stays your choice (saved in settings). **Hover** it for a card
  with all three as bars (how much is **used**: Codex's own `/status` shows what is left), the
  tokens and price (this session and today), and when each limit starts over ("resets in 2h 10m").
  Without plan numbers it shows the context. Codex writes these numbers to its session files. Claude
  gives them only to a *status line* program, so AgentDeck starts its Claude panes with one
  (`--settings`, a small file in `state\`): after each reply Claude hands the numbers to
  `agentdeck statusline`, which saves them for the bar, along with which conversation the
  console has (so a restart resumes the right one). Your Claude settings are not changed,
  and if you have a status line of your own AgentDeck leaves it alone (no plan bars then).
  Claude reports them on Pro and Max plans, after the first reply of a session. A tab
  started before AgentDeck asked for them (v0.1.45) keeps running without them: **Restart**
  it (it goes on with the same conversation).
- **Other consoles:** the CPU and memory their programs use. Hover for the last two minutes.
- **On the right:** the space's branch and uncommitted changes,
  what the agents used today (in the cost chip when an agent tab is in front), and this PC's CPU and memory (hover for the last two minutes).
- When the window is narrow the less important parts are left out.
- **Settings → Consoles** sets how long the mouse rests before a hover card opens (0.3 s by
  default), and turns the bar off, or each part of it: context, tokens, dollars,
  plan use, git, today, CPU / memory. With **dollars** off the bar counts tokens
  instead (handy on a subscription, where there is nothing to pay per token).

## Inbox and notifications

- **The inbox** (the tray icon in the top bar) lists every console: first the ones that
  **need you**, then those **working**, then **quiet** and **ended** ones. The orange number
  on it counts the ones waiting for you. Click a row to jump to that console.
- **The repo of each pane.** On a space's Overview every pane card, and every card of its board,
  shows the git repository the pane works in: its name, its branch and what is not committed yet
  (`3 changed +40 −12`, in git's colors: yellow changed, green added, red removed). On a card,
  hover the line to see the files (modified, new, deleted). AgentDeck finds the repos by itself:
  the space's folder if it is a repo, every repo one level under a projects folder, and the repo of
  each pane's folder. It looks again every few seconds.
  A card leaves the line out when its repo is the space's own folder: the branch and changes are
  already at the top of the page.
- **The board** (Ctrl+Shift+B, or "Board" in Ctrl+K; Settings → Consoles can make the inbox button open it instead of the list) shows
  every open console as a card in the column of what it needs from you: **Needs you**, **Working**
  and **Done** (quiet or ended; an ended one that failed says so in red). It lists agents only by
  default; untick *Only agents* to see servers and shells too. Click a card to go to that console;
  *Back to the spaces* (or the same keys) returns.
  A single space can be seen the same way: on its Overview, **View: Cards / Board** (small switch
  above the panes; remembered, also "Show panes as a board or as cards" in Ctrl+K) swaps the pane
  cards for the board, with a fourth column, **Not running**, for the panes that are stopped (click
  one to start it). Cards stays the default.
- **The Git view of a space.** On its Overview, **View: Git** shows the space's repository. A
  space that works in several (its folder holds many projects, or its panes are in different
  repos) has a drop-down of them all, each with its branch and how many files changed, the ones
  with changes first. A start most names share is left out (the tooltip has the full name).
  For the repo open:
  - **Who it acts as:** the name and email on its commits, what it pushes with (its GitHub login,
    SSH key, or this PC's own), and each agent pane's account; a warning when the repository
    belongs to another account. **Git accounts…** opens the *Git accounts* box (below).
  - **Changes:** the files staged and not, with + (stage), − (unstage), ↶ (throw the changes away;
    it asks first) and *Stage all*. The first changed file opens by itself; click another for its
    diff: line numbers, the words that changed inside a line brighter, the text selectable,
    drag the line between the list and the diff to give one side more room (double-click: back as it was), *Unified* or *Side by side* (old on the left, new on the right), *Copy* for the whole diff,
    *Open in editor* (at its first change), and *Who changed each line* (blame). Write a message and *Commit*:
    it is made as the space's identity. The branch menu switches branches, makes a new one, deletes one
    (it says first if commits would be lost), or merges another branch in; *Fetch*, *Pull* (only when nothing needs merging) and *Push* use the
    space's login.
  - **Conflicts:** a merge that stops shows a banner with *Abort merge*. A file in conflict (!)
    opens as a three-way merge, like VS Code's: each place your branch or the other one changed,
    the two side by side with *Take …* boxes and the result under them. What only one side changed
    is already taken; where both changed, tick one, both (*Put … first* sets the order, and changes
    that don't overlap can be merged into the same lines) or *Keep neither*. Then *Save and mark
    resolved*, and commit. *Open in editor* opens the file as it is, at its first conflict.
    *Simple* picks per conflict from the markers in the file instead.
  - **History:** the commits of every branch with a graph; click one for its files and their diffs.
    In a narrow window the commit opens under the list (*Close* gives the list its height back),
    and Changes and Compare stack the same way when narrower still.
    *Lanes: Compact* gives lanes as they free up (narrow); *Per branch* keeps one lane per branch for
    its whole life, main far left and develop next (steadier with git-flow); *VS Code* draws it as
    VS Code does: lanes move left as others end and keep their colour, the checked out branch in
    its own.
  - **Stash:** put your changes aside (new files too) and *Pop*, *Apply* or *Drop* them later.
  - **Compare:** what one branch adds to another, e.g. your branch to *main* (the one it starts
    with; pick either side). It says how many commits each is ahead, lists the files changed since
    the two parted with their lines added and removed, and shows the diff of the one you click.
    Only commits count: nothing is checked out or changed.
- **Git accounts.** Your accounts on the left, the picked one's form on the right: its name, its
  icon (Person, Work, Home, Star or Heart, also shown in *Edit space*), the
  name and email for commits, how it pushes (this PC's login, *Sign in…* to GitHub in a terminal
  for this account only, or an SSH key file), and a box for each space that uses it. With a
  sign-in or a key, **Push** on the Git view and `git push` in the space's consoles both go out as
  that account (restart consoles already open). **Save**
  changes it everywhere it is used; **Delete** forgets it and its spaces go back to this PC's own.
  *This PC* lists every space with what it commits and pushes as, and a box to give it another
  account there.
- **Recent**, at the bottom of the inbox, lists the last things consoles wanted (needs you,
  finished, crashed) with how long ago; click one to go there.
- **When does a console need you?** When an agent finished and waits for your next
  message, rang the bell, sent a notification (Claude Code does), reported it is blocked
  (see *Program status* below), or when a pane ended or crashed.
- **Notifications.** With AgentDeck in the background, a Windows notification shows up and
  the taskbar button flashes; click the notification to go straight to that console. A tab
  that already has its orange dot doesn't notify again until you look. An agent that is
  done with a reply gets a Windows notification only when the reply took a minute or more;
  after a short one the tab gets its dot and the taskbar flashes. A tab you close or stop
  yourself doesn't notify. Pause them all from the tray menu.
- **Program status (for tool makers).** A program can say how it is with OSC 7501:
  `ESC ] 7501 ; state=working|blocked|done|idle ESC \`. `blocked` = needs you; the others
  drive the spinner and the check on its tab.

## Tasks (worktrees)

A **task** gives an agent its own copy of the repo on its own branch, so two agents never
edit the same files.

1. In the space, **+** at the end of the tabs → **own copy** beside an agent. Or right-click the
   space (or use its **⋯**) → **New task…**, or **Ctrl+K** → *New task in …*. A task belongs to **one git
   repository**. AgentDeck finds the repos of the space by itself (its folder if it is one, the
   repos one level under a projects folder, the folder of each pane); with several, the dialog
   has a **Repository** list. Two repos can each have a task of the same name: they show as
   *repo · name*. If the space has no repository at all, AgentDeck asks whether to make one in
   its folder (`git init` and a first empty commit; never in your home folder).
2. Give it a name, the branch to start from, and Claude, Codex or a shell, with an optional
   first message. AgentDeck makes a folder beside the repo on the branch `task/<name>` and
   starts the agent there.
3. The task sits **under its space** in the sidebar with its branch, the lines changed
   (`+4 −1`) and what its agent is doing. Double-click the space to hide or show its tasks.
4. **Open the task** and its header has **Review** (the Git view on its folder: the changes not
   committed yet and the history), **Merge…** and **Discard…**. **Right-click the task** to *Open in editor*, *Merge into its branch…*, *Push and open
   a PR…*, open a *New console in this task*, or discard it. Merging and discarding ask
   first; a merge with uncommitted work or conflicts changes nothing.

## Keeping consoles running

- Consoles run in a small background process, so they **outlive the window**. Closing
  AgentDeck asks what to do; **Keep them running** leaves them working, and they come back
  in their tabs, with their history, when you open AgentDeck again.
- **Updates** restart AgentDeck the same way: keep the consoles and they carry on.
- **After a restart of the PC** the consoles that were open open again; Claude Code panes
  resume the conversation they had.
- **Whenever a Claude Code pane starts** (also after it stopped by itself) it picks up the
  conversation it had last: by its name (`/rename`) when that name is used only once in the
  folder, otherwise by its id. A pane with its own `resume` in the config keeps that one.
  Which conversation that is comes from Claude itself (through the status line above), so
  `/clear`, `/resume` or another Claude in the same folder don't confuse it. With a status line
  of your own AgentDeck goes by the newest session file in the folder instead.
- **If a tab loses its console** (the connection drops), it connects back to it by itself
  within a couple of seconds, and the program goes on as if nothing happened. A tab says
  *ended* only when its program really stopped.
- To choose for good, Settings → Startup → *When AgentDeck closes*: keep running, stop all,
  or ask.
- **From another terminal.** `agentdeck console attach web/api` takes the console over in the
  terminal you run it in (Windows Terminal, PowerShell, cmd): it redraws the screen, shows what the
  console prints and sends what you type, resizing with the terminal. **Ctrl+\** lets go (the
  terminal comes back as it was), and the console keeps running. Only one viewer has a console at a
  time: the AgentDeck window lets go while you are in (its tab says *In another terminal*) and takes
  it back by itself when you let go (if
  the window or another terminal takes it, you are told and dropped). It needs the AgentDeck
  console process to be running, which it is while AgentDeck is open.

## Phone

Watch your consoles and answer them from your phone, with nothing to install on it: AgentDeck
serves a small web page, and the phone opens it in its browser.

- **Turn it on:** Settings → Phone → **Turn on and pair a phone** (or the *Serve a page for my
  phone* switch). It is off until you do, because it opens a network address on this PC. The
  Phone card applies its changes at once, with no Save button, and the page starts listening
  within a couple of seconds. It is served by the background process that keeps your consoles,
  so it works while the window is closed.
- **Network:** *Tailscale* (recommended: only your own devices reach it, from anywhere, encrypted;
  needs Tailscale on the PC and the phone), *Local Wi-Fi* (plain HTTP: anyone on that network
  could read what the phone sends, including its login) or *Both* (Wi-Fi at home with no VPN to
  turn on, Tailscale away from home). Settings asks you to confirm before it turns Wi-Fi on.
- **HTTPS over Tailscale.** Tailscale can give this PC a real certificate for its Tailscale name
  (like `my-pc.tail1234.ts.net`). Turn on **HTTPS Certificates** once on the DNS page of the
  Tailscale admin console (Settings → Phone has a link when it's off); AgentDeck asks Tailscale
  for the certificate by itself (within 10 minutes) and renews it. Settings → Phone then shows an
  **HTTPS** row with the name, and the page answers `https://<name>:<port>` too. On HTTPS the
  phone shows no *Not Secure* label, offers its own install, keeps the page so it opens with no
  connection, and can get notifications. But an HTTPS page only uses Tailscale: a phone browser
  won't let a secure page talk to the plain Wi-Fi address.
- **One pairing code, both networks.** Settings → Phone shows one QR code. With Wi-Fi on, it opens
  the Wi-Fi address: a page (or Home Screen icon) from there uses whichever answers, Wi-Fi at home
  and Tailscale when you're away, by itself (no notifications there: an iPhone only gives them to
  HTTPS pages). To get notifications instead, open `https://<name>:<port>` in Safari and add that to
  the Home Screen; it then needs Tailscale on (at home it still goes straight over the Wi-Fi).
- **From anywhere, with no VPN on the phone (Tailscale Funnel).** Off unless you turn it on, under
  the HTTPS row: *Also from anywhere, with no VPN on the phone*. It asks first, then publishes the
  page on the internet at `https://<this PC's Tailscale name>` through Tailscale Funnel, so a paired
  phone reaches it on mobile data without the Tailscale app. The first time, Tailscale may ask you
  to allow Funnel for this PC: Settings shows the link. Because anyone can reach that address and
  the page can type into your consoles, it is kept tight:
  - **No pairing there.** Only phones paired at home or over Tailscale can use it (a paired page
    carries its login over by itself, with a one-time code).
  - **Five wrong tries an hour** from one caller and it closes for that caller (sixty from all callers
    together closes it for everyone) for the rest of the hour.
  - **A phone unused for two weeks** is refused there until it is used once at home or over Tailscale.
  - **A Windows notification each time a phone uses it** (at most every 10 minutes per phone, even
    with notifications paused), and a line in the log. Click it to open Settings, where you can turn
    it off and revoke the phone.
  - **It turns itself off** after 1, 4 (the default), 12 or 24 hours, or never if you pick that, and
    whenever AgentDeck's background process ends (closed, crashed or the PC restarted): Tailscale only
    publishes it while AgentDeck runs.
  - **Logins carried over** to it (a Home Screen copy, the page moving address) count as the phone
    they came from: same age, named after it, and revoked with it.
  - **Watch only** lets phones read the consoles there without typing, pictures, restarts or new logins.
  A phone tries Wi-Fi first, then Tailscale, then the internet address.
- **Windows Firewall.** The first time AgentDeck takes connections, Windows asks once, with a box
  for private and one for public networks, and blocks the one left unticked. Tailscale counts as a
  private network, so a phone can be shut out of it without anything else saying so. Settings →
  Phone checks: if the firewall blocks AgentDeck on one of the networks the page listens on, it
  says so (*Windows Firewall blocks AgentDeck on Tailscale…*) and **Allow it** fixes the rule
  (Windows asks for an administrator first).
- **Pair a phone once:** Settings → Phone → **Pair a phone**, scan the QR code with the phone's
  camera, or type the **6-digit code** shown under it (the Home Screen copy of the page can't scan: a
  scan opens Safari). The code works once, for five minutes, and five wrong tries throw it away. The phone keeps a long random token; only a
  hash of it is stored on the PC. Without a QR code: `agentdeck phone pair` prints it.
- **The page stopped?** Settings → Phone checks that the page really answers at its addresses: if
  it doesn't, it says *Not answering* with **Restart the page** (turning the switch off and on does
  the same). `agentdeck phone status` and `agentdeck phone restart` from a terminal.
- **Notifications on the phone.** In the page's **⋯** menu, *Turn notifications on*. The phone
  then gets a notification whenever the PC would show one while you are away from it (a console
  needs you, an agent finished a long reply, something crashed); tap it to open that console
  (opening AgentDeck on the phone within ten minutes of one does the same, once).
  *Send a test* checks it. The first time the page is opened from the Home Screen it offers
  this with one tap (*Get notified on this phone*); once allowed, a new icon turns it on by itself. It needs the HTTPS address (see *HTTPS over Tailscale*), and on an
  iPhone the page added to the Home Screen and opened from there (iOS 16.4 or later). Each
  notification is encrypted for that phone, so Apple's or Google's push service only carries it.
  Revoking a phone stops its notifications. Free: no accounts. They come with the PC's window
  closed too: then AgentDeck's background process sends what the consoles say themselves (Claude
  Code's notifications) and crashes. Settings → Phone shows 🔔 next to the phones that have them on,
  with *Send test*, and *Notify the phones about* lets you leave whole spaces out; a single console:
  right-click its tab → *Mute on the phone*.
- **When a phone connects** the PC shows a notification (*Pixel connected (Tailscale)*), the first
  time and again whenever it comes back after half an hour or more away.
- **On the phone:** the consoles grouped by space (in the space's color), each with what it
  printed last and how it is: *Needs you* (an agent waiting for you, amber, first), *Working*
  (green), *Idle* (a console at its prompt) or *Ended*. Tap one to read its screen, in the same
  colors as on the PC, and type straight into it.
  The screen is **live**: the PC sends it each time it changes (within a tenth of a second), with
  the cursor shown as a blinking block;
  an old phone browser that can't take that asks every second or so instead.
  The small handle above the keys hides the letters (and shows them again): more of the console,
  with the digits, arrows and ⏎ still there for answering a menu.
  Above the phone's keyboard: Esc, Tab, ~ | / -, the arrows, a sticky Ctrl (tap it, then a letter)
  and the digits. The ⌨ key at the right switches to the phone's own keyboard (and back).
  **Fn**, beside the space bar, opens a panel above the letters, with F1–F10,
  brackets and symbols, Home, End, PgUp, PgDn, Ins and Del, and **picture or screenshot…**:
  pick one on the phone and it is pasted into the console, as Ctrl+V with a picture does on the
  PC (for Claude Code). It is made at most 2000 pixels a side, put on this PC's clipboard (what
  was copied there before is replaced) and the console gets Alt+V.
  Ruled lines drawn as wide as the PC's console are shortened to the phone's screen.
  If the page stops answering (a background AgentDeck from before an update, say), the window
  serves it itself while it is open.
- **Put it on the Home Screen.** The page offers it at the top of the list: *Show me how* names the
  buttons (on an iPhone: Share, then *Add to Home Screen*). It then opens full screen, like an app.
  A phone only shows its own install question for secure (HTTPS) pages, so on a plain address
  the page asks in its own words (with HTTPS over Tailscale the phone asks itself). *Not now* hides it for good.
  On an iPhone a Home Screen copy has its own storage, so it needs its own login. Add it from a
  Safari that is already paired, whichever way you add it (Share → *Add to Home Screen*, with or
  without *Show me how*): while the page is open the PC gives it a **one-time code** (good for half an
  hour, renewed every ten minutes and whenever you come back to the page) and the page keeps it in
  its address, which is what the icon saves. The copy trades the code for a login of its own the first
  time it opens, so it appears as its own phone in Settings (*Name (Home Screen)*) and can be
  revoked on its own. A code works only once, so a second icon needs the page to be shown again
  first (it fetches a new code by itself). Your Safari login is never put in the address, and what
  the icon keeps is a used-up code. If the copy ever asks to pair (the icon was opened after the
  half hour, or the code was already used), type a fresh 6-digit code in it. Android needs none of
  this: its home-screen app shares the browser's login.
  **Start from the Wi-Fi address.** At home it needs no VPN. The icon opens the address the page was
  at when it was added, but **the phone keeps the page for a week** (the page and its icon images,
  nothing else), so an icon that has been opened once with a working connection starts even when
  that address does not answer (you are away from home, the PC's Wi-Fi address changed, the VPN is
  off), and then uses whichever of the PC's addresses works, or shows *Can't reach your PC*, instead
  of a black screen. The page compares its version with the PC's and renews itself when the PC
  has a newer one. If the phone dropped its kept copy (little storage, a week without opening it) a
  dead address still gives Safari's own error, and the icon needs one working open to be kept again.
  Pulling the open page down to reload checks that its address still answers; if not, and another
  one does, it goes there with the login instead of ending on Safari's error page, and if nothing
  answers it shows the *Can't reach your PC* screen. Safari labels every `http://` page *Not
  Secure*: over Tailscale the traffic is encrypted by Tailscale itself anyway, over Wi-Fi it is not
  (HTTPS over Tailscale, above, removes the label).
- **Which address the phone uses.** The PC tells a paired phone all its addresses (Tailscale and
  Wi-Fi) and its own id. On opening, the phone asks each one "are you there?" and uses the Wi-Fi one when it
  answers (at home, no VPN needed) and Tailscale otherwise; if the connection drops later (you left home) it switches
  by itself. When the phone changes network (Wi-Fi to mobile data, say) or you come back to the page,
  it looks for the PC again at once, and a request that gets no answer within a few seconds is given
  up on instead of waiting for ever. It only trusts an address that answers with the PC's id, so an address that has since
  gone to another device is ignored and the phone's login is never sent to it. The phone asks the PC
  for its addresses again every minute, so a changed one is picked up. If none of the stored ones
  answers, it uses the address the page was opened from. The **⋯** menu lets you force *Wi-Fi only* or
  *Tailscale only*.
- **When the PC does not answer** (AgentDeck closed or asleep, the Phone switch off, Tailscale off,
  another network), the page shows a *Can't reach your PC* screen with what to check and the
  addresses it tried, retries by itself every few seconds, and goes back to your consoles when
  the PC answers. If the page itself can't open at all (Safari's own error), the phone never
  got as far as this page: check the same things, and that the address and port are the PC's
  current ones (an icon added from an old test address keeps pointing there).
- **Reload:** pull the page down from the top (or from the title bar in a console), or tap ⟳ in the list. It
  loads the newest page and fresh data, and comes back to the console that was open.
- **Restart a console** with the ↻ button at the top of its screen: what runs in it stops and
  starts again, and a Claude pane picks up its session.
- **Revoke a phone** in Settings → Phone, or `agentdeck phone revoke <id>` (`phone list` shows
  the ids). Ten wrong tries from one address lock it out for ten minutes.

From an open console, the phone's Back button or swipe returns to the list, like the ‹ arrow.

## Moving around

| Keys | What |
|---|---|
| Ctrl+K | search and run anything (spaces, panes, actions, this manual) |
| Ctrl+Shift+B | the board: agents in columns by what they need from you |
| Ctrl+B | show or hide the sidebar |
| Ctrl+Alt+Space | show or hide AgentDeck from anywhere in Windows (changeable in Settings) |
| Ctrl+↓ / Ctrl+↑ | next / previous space |
| Ctrl+1 … 9 | go to space 1 … 9 |
| Ctrl+Backtick | back to the previous space |
| Ctrl+Tab / Ctrl+Shift+Tab | next / previous tab |
| Ctrl+Shift+T | reopen the last closed tab |
| Ctrl+Shift+PageUp / PageDown | move the tab left / right |
| Ctrl+Shift+F | find in the console |
| Ctrl+= / Ctrl+− / Ctrl+0 | console text bigger / smaller / normal |
| F1 | this manual |

The **?** button in the top bar shows these too (and opens the manual). **The space switcher** (Ctrl+Alt+Space)
lists your spaces by recent use: Enter opens one, → shows its tabs.

**Changing the keys.** Settings → Keyboard shortcuts lists every action above (except the
Ctrl+Alt+Space hotkey, which has its own setting): click one, press the new keys, Esc cancels. *Off*
turns an action off, *Reset* brings the usual keys back. Keys already used by another action are
refused, and a letter or digit needs Ctrl or Alt (only F1…F12 can be used alone, so typing is never
taken). "Go to space 1…9" is one setting: its modifiers go with the keys 1 to 9. In the config
file it is `[settings.shortcuts]` (only the ones you change), or from the command line:
`agentdeck set settings shortcuts.next_tab=Ctrl+J`.

## Settings and looks

- **Settings** (the gear at the bottom of the sidebar): launch with Windows, start
  minimized, close to the tray, what happens when AgentDeck opens (nothing, autostart,
  restore what was running) and closes, the show/hide key, background consoles, Ctrl+wheel
  text size, updates, the default shell, and the **editor** files open in (VS Code, Cursor,
  Windsurf, Zed, or your own command such as `rscode {file}`, with {file}, {line} and {folder}):
  the Git view's *Open in editor*, a task's *Open in editor*, and Ctrl+click on a file in a
  console use it.
- **Themes.** Built in: midnight (default), daylight, ember, forest, neon and
  high-contrast. The theme editor changes any color, font, corner and spacing live; themes
  are files in `Documents\AgentDeck\themes` and reload when changed. **Density** (compact,
  comfortable, spacious) sizes the whole window.
- **Light and dark.** In the theme editor, turn on **Follow Windows light or dark mode**
  and pick a theme for each mode. The window switches by itself when Windows changes mode
  (Settings → Personalization → Colors). From a terminal: `agentdeck set settings
  theme_auto=true theme_dark=midnight theme_light=daylight`.
- **Christmas season decorations.** Open the gear menu and choose **Theme**.
  Pick a style to see it immediately behind Spaces and the consoles. Choose
  **Save & use** to keep it, or **Cancel** to restore the previous look.
  Disable **Animate lights** for steady lighting. Turn off **Show decorations**
  to keep the glass alone. Blinking lights redraw the window 10 times a second, and hold still
  while AgentDeck isn't the window in front.
- **Glass panels.** Turn it on in the theme editor (gear menu → **Theme**), or `agentdeck theme set
  window.glass=true` on your own theme. Off, it costs nothing; on, about the same as off.
  Glass opacity controls how much background shows through.
  Diffusion spreads the glow. Pane cards, tabs and action buttons share the **Hover tint** setting.
  In split view, each active tab joins the panel. Hovering over an inactive tab
  shows a rounded highlight above the panel. Window opacity is independent.
- **AgentDeck opens as you left it.** The window comes back to the same spot, size and maximized or
  not, on the same screen (in the default place if that screen is not connected any more). It also
  comes back to the space you had in front, each space's tab and the split view, as soon as the
  consoles are back; it stops putting things back the moment you click or type. (Kept in
  `state/ui.json`, on this PC only.)
- **The tray icon** shows or hides the window, starts and stops spaces, pauses
  notifications and quits.
- **Updates** are offered once a day from the status bar (or `agentdeck update`); every
  download is checked against its published SHA-256.
- **The same config on several PCs.** `agentdeck sync use <folder>` keeps the config file, themes
  and templates in a folder that OneDrive, Dropbox or git syncs; the state of the console process and
  the phone page, the logs and the backups stay on each PC. Details in [CONFIG.md](CONFIG.md); write
  folders as `~\code\api` or `%PROJECTS%\api` so they fit every PC.
- **When something is wrong:** *Diagnostics* (in Ctrl+K, or `agentdeck doctor`) checks the
  programs your panes need, their folders and recent errors; its *Open logs* button shows what ran
  and how it ended.

## Command line

Everything the window does is also a command, and every command takes `--json`:

```
agentdeck space add web --name "Web" --folder ~\code\web --color "#1565C0"
agentdeck pane add web api --command "npm run dev" --autostart --restart on-failure
agentdeck pane add web ai --agent claude
agentdeck space add shop --template node --folder ~\code\shop     agentdeck template list
agentdeck forward add web --ssh dev@vps --local 5173   agentdeck forward list | rm web 5173
agentdeck space export web -o web.toml       agentdeck space import web.toml --folder ~\code\web
agentdeck template save web "Web stack"      agentdeck template rm "Web stack"
agentdeck start web            agentdeck stop web            agentdeck status
agentdeck set web/api startup.ready.port=3000
agentdeck import launcher.bat --write
agentdeck discover             agentdeck doctor              agentdeck update
agentdeck manual [topic]       this manual in the terminal
agentdeck phone pair | list | revoke <id>   the phone page: pair a phone with a QR code
agentdeck phone status | restart            whether the page answers; start it again
```

Full reference: [AI-INTERFACE.md](AI-INTERFACE.md), [CONFIG.md](CONFIG.md),
[STARTUP.md](STARTUP.md), [THEMING.md](THEMING.md).

Everything the window does is also a command, so an agent can do it too (through the MCP
server's `agentdeck` tool):

```
agentdeck machine list | hosts | add <id> user@host [--keep true] | set <id> … | rm <id>
agentdeck machine test <id> | sessions <id> | open <id> [--attach <tmux session>]
agentdeck agent list | install <agent> | login <agent>
agentdeck tools list <space> | off <space> <name> | on <space> <name> | copy <space> <skill> <folder>
agentdeck git-account list | set <name> email=… | rm <name> | use <name> <space>
agentdeck split <space> claude=60 server,tests [--widths 60,40] | split <space> --off
agentdeck restart <space>/<pane>      agentdeck popout <space>/<pane>      agentdeck usage
```

Installing and signing in from an agent happen in the AgentDeck window, where you watch and type
any password yourself.

## Agents driving agents

An agent in one console can hand work to another and read the answer, with or without the
window open:

```
agentdeck console start web/review --prompt "review src/api.rs; say DONE when finished"
agentdeck console attach web/review            take it over in this terminal (Ctrl+\ lets go)
agentdeck console wait web/review --quiet 8s --lines 80
agentdeck console send web/review "also check the tests"
agentdeck console read web/review --lines 40
agentdeck console list
```

`wait` returns when the console has printed nothing for the quiet time (done, or waiting
for input) or ended. Every console knows its own name in `AGENTDECK_CONSOLE`. A console that
ended still reads: `read` gives what it showed last, with when it ended and its exit code.

**Agents know their space.** Every Claude Code, Codex and Ollama-Claude pane AgentDeck starts
gets AgentDeck's MCP server for that session (unless you registered it yourself; your own
settings aren't changed) and, for Claude, a note naming its space and the other consoles in it,
and its git repositories, asking it to read and restart those consoles instead of starting their
programs in its own shell (where you wouldn't see them). Settings: *Agents get AgentDeck's tools…* turns it off
(`agents_know_space = false`).

**MCP server.** AgentDeck gives it to its agent panes (above); to have it elsewhere, register it
(`claude mcp add agentdeck -- agentdeck mcp`). Agents can read and change spaces, panes and themes, start and stop panes, create tasks, read
output, and drive other consoles (`start_in_background`, `send_to_pane`, `wait_for_pane`),
see a space's repos (`list_repos`, `git_status`, `git_diff`) and work in them as the space's
identity and login (`git_stage`, `git_unstage`, `git_commit`, `git_sync` for fetch, pull and push,
`git_branch`, `git_merge`, `git_stash`, `git_resolve` for a file in conflict; throwing changes
away, pushing, aborting a merge and dropping a stash need `confirm`), open a file in your editor
(`open_in_editor`), run any other AgentDeck command (`agentdeck`: templates, sync, port
forwards, accounts, tasks, doctor…; what removes or replaces something needs `confirm`, and
pairing a phone is left to you), plus `get_manual` to read this manual.

**A browser for agents.** Agents can open a browser tab in a space (you see it) or a headless
browser, and read, click, type, take pictures, read the console and the network, and send any
DevTools command (`browser_open`, `browser_read`, `browser_click`, `browser_type`,
`browser_screenshot`, `browser_console`, `browser_network`, `browser_cdp`…; from a terminal,
`agentdeck browser …`). `browser_devtools` gives the DevTools address for Playwright or Chrome
DevTools MCP. Its DevTools only listen on this PC. `show_image` puts a file in front of you: a
screenshot, a chart, an SVG, a PDF or an HTML page an agent made opens as a browser tab of its
space. A tab an agent opens is temporary (gone when closed, not reopened at the next start)
unless you ask it to keep the page as a browser pane of the space. An agent AgentDeck started
works with its own space's tabs only: it can't open, read or drive another space's.

### Workspace gallery

Open Theme and choose a look under Workspace gallery. Change tabs, background art, spacing and colors independently. Save a named copy to keep it. Close without saving to revert. See [Theming](THEMING.md#workspace-gallery).

In Workspace gallery, place Spaces and the editor independently on either side. Set the status bar to Top, Bottom or Hidden. The Bottom bar option in Settings controls whether it can appear. Mission Control demonstrates a right sidebar and top bar. Lunar hides the status bar.

Use Theme > Desktop and images to set local backgrounds and icons, or try [Alpine Silver](THEMING.md#desktop-and-images). The desktop menu and open panes list can be switched off independently of the artwork.

## Layouts

Open the gear menu and choose Theme: **Layout** switches between [layout packages](LAYOUT-PACKAGES.md) and **Install layout…** adds one. An active package also has a Layouts menu at the top; choose default there to return to the standard desktop. While a form or the theme editor is open, the window shows the standard desktop.

In a package layout, open Machines to manage configured SSH, Docker and WSL sessions. A package composer requires review before sending terminal input. See the [layout runtime notes](LAYOUT-PACKAGES.md#compatibility-boundary) for details.

## Machine monitoring in layout packages

Open Machines and enable telemetry for a configured target. This makes periodic connections even when its panes are stopped. Disable it there to stop probing. Panes with matching connection settings share readings. Local metrics cover the computer and system drive.

The normal interval is five seconds. Samples expire after ten seconds. Linux SSH and WSL targets need sh, awk, df and procfs. SSH requires an already trusted host and noninteractive authentication. WSL can start the selected distribution and reports its Linux environment. Docker needs a running Linux container with cgroup v2, sh, awk, cut, sleep and df. Docker CPU is relative to the configured quota. Memory includes cgroup cache. Unlimited CPU or memory limits yield unavailable metrics. Remote disk figures refer to the filesystem at /, which may be shared.
