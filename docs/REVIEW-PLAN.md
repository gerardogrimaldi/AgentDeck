# Review plan: the app against its docs

A loop: each round takes the next unticked area, tries what the docs promise, fixes what is
broken, and ticks it here.

## Rules (decided by the maintainer)

- Clear bugs are fixed on the `review` branch, one commit each, and reported after the round.
  Anything that changes behaviour: ask first. No merge, push or release without a yes.
- Alignment, cut-off text and wording are fixed directly. New layouts or moved buttons: show a
  picture first.
- Everything gets reviewed. Tasks first, then the manual top to bottom.
- Test on a copy with its own `AGENTDECK_HOME` and throwaway repos. Never touch the installed
  app.

## Each round

1. Read the area's manual section (and README, CONFIG, AI-INTERFACE where they cover it).
2. List every promise. Try each one in the test copy (window, CLI, MCP as written).
3. Mark it: works, broken (fix, with a test where possible), docs wrong (fix the docs), or
   needs the maintainer (phone, real SSH machine, sign-ins).
4. Run the four checks, commit, note the results below, report.

## Areas

- [x] 1. Tasks: bugs (merge, discard, PR, open in editor, several repos, CLI, MCP)
- [x] 2. Tasks rework: "in its own copy" in **+ → New agent**; visible Review, Merge and
      Discard on the task; also in Ctrl+K. Picture first.
- [x] 3. Getting started, setting up agents, first run
- [x] 4. Spaces and panes: sidebar, cards, edit forms, templates, share, import
- [x] 5. AI accounts and git identities
- [x] 6. Startup options and where a pane runs (WSL, Docker)
- [x] 7. Tabs and split view
- [x] 8. Browser tabs
- [x] 9. Consoles
- [x] 10. Bottom bar and spending
- [x] 11. Inbox, board, notifications, program status
- [x] 12. Git view and Git accounts
- [x] 13. Keeping consoles running, console attach
- [x] 14. Shortcuts, Ctrl+K, settings, themes, Doctor, sync, updates
- [x] 15. Command line and MCP (every command and tool in AI-INTERFACE.md)
- [x] 16. Layouts and machine monitoring
- [ ] 17. Needs the maintainer: phone, Funnel, SSH machines, port forwards, Linux
- [x] 18. Old design docs (CONFIGURABLE-WORKSPACE, HERDR-*, GEAR-ICON, NEXT, IDEAS): ask which
      to delete or update

## Results

### Round 1 (area 1, started)

- Fixed: merging a task failed when something held its folder for a moment (git half removed
  it, the retry failed), and the task could then only be discarded.
- Fixed: task merges and pushes now use the space's git identity (they used this PC's).
- Fixed: discard could say "nothing is lost" for a folder it couldn't read, or one moved off
  its branch.
- Fixed: accented names lost letters in the branch; a task with no commits was pushed anyway;
  the `create_task` MCP tool took any agent name; the New task dialog was cut off in a normal
  window when accounts were set up.
- Works: several repos, same name in two repos, merge and discard from the window and the CLI.
- Needs the maintainer: a real pull request on GitHub; Open in editor (opens your editor).
- Not tried yet: the first message to an agent (needs a signed-in Claude or Codex).

### Round 2 (area 2)

- Chosen: an "own copy" button beside each agent in the + menu (opens New task with that agent
  picked); Review, Merge and Discard in a task's header. Built, plus New task in Ctrl+K.
- Review shows the Git view of the task's folder: there is no single diff of the whole task
  against its base branch yet.

### Round 3 (area 3)

- Fixed: `.bat` import missed `cd folder && program`, kept `call` and redirections, and dropped
  other commands without saying. A new form opened scrolled to where the last one was left.
- Fixed in the manual: the empty space's cards open a filled-in form (not "one click").
- Works: new space, start cards, Start, consoles coming back, setup card. Install commands on
  npm are the makers' own packages.
- Not tried: Install and Sign in (they download and need your login).
- To decide: Save and Cancel of a long form are only reachable by scrolling to the end.

### Round 4 (area 4)

- Fixed: a template saved as "My stack" could not be used by that name, only as `my-stack`.
- Fixed in the manual: right-click on a space does not offer Edit space or Duplicate (they moved
  to the space's menu; duplicating a whole space is gone).
- Works: export leaves out secrets, sessions, identity and the home folder; import; templates;
  pane move, duplicate, delete (asks first); Edit space; card start and temporary terminal.
- Not tried: dragging to reorder, the Share file dialog, dropping a file on the window.
- To decide: should "Duplicate space" come back?

### Round 5 (area 5)

- Fixed: an account name with capitals or a space ("Work Claude") could not be saved, and left
  an empty login folder behind.
- Works: a space's git name, email and SSH key reach its consoles and commits; `git-account`
  set, use, list, rm (spaces keep their copy); the Git accounts box; Settings.
- Not tried: Add and sign in, Sign in, a GitHub login folder, restarting an agent on another
  account (they need real logins); the AI accounts box (it shows real logins).
- For area 9: a console that ended with an error later reads "ended" / "needs you"; `stop` on
  it says it "didn't stop after Ctrl+C".
- For area 14: Ctrl+K finds nothing for "account".

### Round 6 (area 6)

- Fixed: `ready.output` matched the pane's own command as AgentDeck echoes it, so dependents
  started at once. A space's startup `delay` was ignored.
- Works: waiting on a port or an output line, pane delay, pre_start (and its failure), restarts
  with backoff and giving up, the waiting timeout; autostart, order, days, hours, missing path.
- Commands checked, not run: SSH, tmux, WSL, Docker, port forwards (nothing here to connect to).
- To decide: "When opened" in Edit space does nothing (nor `on_close`, `max_parallel_starts`):
  build it, or take it out of the form? Environment variables of an SSH, WSL or Docker pane do
  not reach the other side, and nothing says so: pass them, or say it in the form?

### Round 7 (area 7)

- Fixed: a tab moved with the keys could end up out of sight; in a split view the "typing into
  several consoles" warning ran over the neighbouring consoles; a click on a menu over a split
  view also focused the console behind it.
- Works: overflow counts, Ctrl+Tab, move, middle click, reopen, split by drag and by menu,
  divider, one console alone and back, broadcast, rename, move to space, own window, close others.
- Not tried: dragging a tab out of the window; agent spinner and check (no agent run).
- To decide: the "Split right/down with" list is in alphabetical order of ids, not tab order.
- For area 9: after the window was resized to very wide, typed text showed in the middle of the
  old PowerShell prompt line.

### Round 8 (area 8)

- Fixed: a link that opened a new tab from an agent's temporary tab saved it as a browser pane;
  a browser pane deleted while the window was closed came back at the next start.
- Works: every `browser` command (headless); tabs in a space, links that open a tab, address bar,
  back, forward, reload, the site button, the page stepping aside under a menu, temporary browser.
- Not tried: DevTools and "Open in browser" buttons, clearing cookies, a secure (https) page,
  signing in once for all tabs, scrolling by pixels.
- To decide: a link that opens a new tab from a *saved* browser pane saves one more pane each
  time. Keep, or make those temporary with a "keep" action?

### Round 9 (area 9)

- Fixed: Stop on a failed console sent Ctrl+C, said it "didn't stop" and changed its exit code;
  a console started behind another tab was resized when first shown and PowerShell typed over
  its prompt; "No results" hid under the find box's buttons; Ask several agents left out agent
  panes with their own command.
- Works: the ended console's veil and bar; select by drag, word and line; Ctrl+C with and
  without a selection; right-click copy; paste; find with Enter and Escape; text size; Ctrl+click
  on a picture (open in a tab) and a script (ask, run); closing a tab; Ask several agents.
- Not tried: pictures to Claude Code, web links, opening code in an editor, dropping a file,
  Save output, Claude colours, the Shift+drag hint for programs that take the mouse.
- To decide: (1) a failed console waiting for Enter reads "waiting" in `status` and on its card,
  the same word as one about to start: give it its own word? (2) `start` on a pane that already
  runs says so and leaves the window on the tab it shows: bring that pane's tab to the front?
- For area 10: the bottom bar counted that waiting console as running (3) while the sidebar
  said 2.

### Round 10 (area 10: bottom bar)

Works: tab name, state, model, cost chip (click and "Spending" list), meter (click and card with
"resets in"), CPU/memory and its graph, branch and changes, today's use, the PC's figures, the
drop order in a narrow window, Settings → Consoles switches.

Fixed:
- Overview bar counted a failed console waiting for Enter as running.
- A separator was left at the end of the bar when what followed it didn't fit.
- Narrowing the window could leave the tab in front out of sight.
- Spending card: a wide gap between the icon and the name.
- Repeated data (maintainer): pane cards and the space's board repeated the header's branch and
  changes; the bar said today's total twice.

Question for the maintainer:
- On a space's Overview the branch and changes are still both in the header and in the bottom bar.
  Keep both, or leave them out of the bar there?

### Round 11 (area 11: inbox, board, notifications, program status)

Works: inbox groups and count, Recent, board (Ctrl+Shift+B, "Only agents", card click), a space's
board with "Not running" (click starts), bell, OSC 9 message, OSC 7501 blocked.

Fixed:
- A console started from the CLI or by an agent that failed in its first seconds raised no alert
  and kept no stop report.
- A pane marked as an agent but running a plain command was missing from "Only agents".
- A space's board repeated the space's name on every card.
- A tab cut at the edge of the strip faded to unreadable with no count beside it.
- A console tab's tooltip showed the path of agentdeck.exe when the program set no title.

Not tried: clicking a Windows notification, pausing from the tray, the setting that makes the
inbox button open the board, the phone's notifications.

### Round 12: Git view and Git accounts

Works: the identity card, staging, committing as the repo's identity, Push, Fetch, Pull, the
history graph and its lane styles, a commit's details, unified and side by side diffs, Copy,
merging with a conflict and the three-way view, finishing a merge, making and deleting a
branch, stash and pop, the questions before dropping a stash or throwing a change away, who
changed each line, dragging the divider, and the Git accounts box.

Fixed: file rows whose buttons didn't line up and long names running under them; commit
messages cut mid letter; a commit's file list and diff leaving the window; long file names
widening the diff column; a conflicted merge reported as "Auto-merging" in green; git's own
long sentence after stashing; uncommitted lines shown as a commit of zeros; the throw-away
question pushing the commit box off; side by side widening a narrow column; every remote
called GitHub.

Not tried: signing in to an account, double-clicking the divider, a space with several repos.

### Round 13: keeping consoles running, console attach

Works: the question on closing, Keep them running (history and what was printed meanwhile come
back), Stop all and quit, both "When AgentDeck closes" settings, consoles opening again after
they were killed, `console start`, `send`, `read`, `list`, attach and Ctrl+\, reading an ended
console, and the messages when a console or AgentDeck isn't there.

Fixed: while a console was attached elsewhere its tab said the connection had dropped and
offered Restart; after an attach, the next command landed a line below the prompt.

Not tried: Claude Code resuming its conversation, an update restarting the window, a real
restart of the PC.

### Round 14: shortcuts, Ctrl+K, settings, themes, Diagnostics, updates

Works: every key in the manual's table except Ctrl+Alt+Space, changing a key (and refusing one
already used), Ctrl+K, Settings from top to bottom, the theme editor, `theme list` and `use`,
follow Windows light or dark, Diagnostics, Check for updates, `sync status`.

Fixed: typing stopped reaching the console after Ctrl+K, the manual, find, the board, the sidebar
or a text zoom; the ? list missed Ctrl+Shift+T and ran off the window; Ctrl+K found nothing for
accounts and put scattered letters above the typed word; the manual said Doctor for Diagnostics;
the Settings footer didn't line up; a cut-off font name; `theme use` said "in use" while the window
was following Windows.

Not tried: `sync use` and `off` (they write this PC's real settings; covered by unit tests),
Ctrl+Alt+Space and its switcher, the tray icon, installing an update, decorations and glass saved
from the editor, changing Windows between light and dark.

Question: should Ctrl+K also open Settings and Theme?

For area 15: the MCP `use_theme` tool has the same follow-Windows case as `theme use`.

### Round 15: command line and MCP

Works: the config commands (spaces, panes, profiles, themes, templates, export and import,
forwards, set, resolve, schema, doctor, manual), consoles, split, pop out, usage, tasks, saved
machines, agent / tools / git-account lists, phone status and list, import, discover, every
browser command, and the MCP tools except the two below.

Fixed: a console ended from a command while a window showed it left its shell or agent running
in its folder, so `task discard` failed; a `data:` address was searched for on the web; the
reference listed commands that don't exist, a `theme set` example that fails and the wrong tab
names; the agents' AGENTS.md missed the git tools and others; `pane list` called a browser pane
"shell"; MCP `use_theme` while following Windows.

Not tried: `update`, `sync use` / `off`, `account add` / `login`, `agent install` / `login`,
`phone pair` / `restart`, `tools off` / `on` / `copy`, `task pr` against a real remote; over MCP,
`open_in_editor` on a real file and `add_discovered` with a real session.

Question: should the command line get `space move` (MCP has `move_item`)?

### Round 16: layouts and machine monitoring

Works: installing the Pulse example from its folder, switching layouts and back, its tabs,
session cards, Search, live reload of an edited layout, the error for a broken one, local
readings, and monitoring turned on and off for an unreachable SSH host and a missing WSL
distro (both read "Unavailable").

Fixed: labels in a package were cut off; the Machines window showed one machine and hid its
buttons, and was titled "Remote sessions"; the two boxes of Install layout had different
widths; "already installed" didn't say what; the manual named a gear menu entry that doesn't
exist.

Not tried: installing from GitHub or a ZIP, readings from a real SSH, WSL or Docker target.

Questions: there is no way to remove an installed layout; add one? Pulse's session cards are
each as wide as their text; should a column stretch its children?

### Round 17: phone page, Docker and Linux

Works: the phone page on this PC only (`bind = ["127.0.0.1"]`, a phone-sized test browser):
pairing by code, a wrong code, the console list, typing, the Fn keys, restart, the menu,
switching off, revoking, the lockout after ten wrong tries, a foreign web origin refused. Docker
panes (folder, command, missing container) and Docker machine readings, which match Docker's.
On Linux, built here and run in an Ubuntu container: the command line, the console host, consoles,
stop and the phone page.

Fixed: switching the phone page off left open live screens streaming; a resting shell read amber
"Idle"; "home" and "pgup" spilled out of their keys; a lost connection read "Failed to fetch"; the
manual named the wrong key for the Fn panel; `stop` and `start` with the window closed were left
for a window that wasn't there; on Linux, Stop and closing a console left the shell running;
`doctor` gave Windows Defender advice on Linux.

Not tried: a real phone (Wi-Fi and the firewall, Tailscale, HTTPS, notifications, pictures),
Funnel, SSH panes, port forwards and SSH readings (they need an SSH server), the Linux window.

### Round 18: Android emulator and SSH

- Phone page in Chrome on an Android emulator (reached with `adb reverse`): pairing by link, console list, Android keyboard and backspace, "Show me how".
- Open question: Android Back leaves the page from a console instead of returning to the list (the page keeps no history).
- SSH against a throwaway container: shell, folder and command panes with quoting, refused port, tmux kept across stop, port forward (reconnects, closes on stop), machine readings, saved machines. No bugs found.
- Still untested: a real phone on Wi-Fi or Tailscale, notifications, picture paste, Funnel, the Linux window.
