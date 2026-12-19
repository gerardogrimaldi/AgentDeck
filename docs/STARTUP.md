# Startup & supervision

> Status: **partly implemented.** All options are in the config and validated. Inside each
> Windows Terminal tab, the `agentdeck exec-pane` supervisor already does: `delay`, `depends_on`
> with `wait_for` (dependency `ready` checked by `port`/`url` TCP connect or `delay`; `output`
> needs the app), `timeout`, `pre_start`, `restart` with `restart_delay`/`restart_backoff`/
> `max_restarts`/`restart_window`, and `env_from` secrets. The window app (milestone 2) adds app-level
> startup: `launch_with_windows`, `start_minimized`, `on_app_start` (nothing / autostart / restore),
> `on_app_close` (keep-running / stop-all / ask), `startup_delay`, space `order`, `when` and
> `when_path_exists`. Milestone 5 (terminals in the window) adds: `ready.output` (the window
> watches the pane's output and marks it ready; dependents wait for that), and `stop_signal` /
> `stop_timeout` for embedded panes (Ctrl+C first, kill after the timeout; `kill` stops at once).
> `notify` works for panes in the window (see *Attention* below). Still to come:
> `max_parallel_starts`, space `on_open`/`on_close`; panes in Windows
> Terminal are still stopped with a kill.

What starts, when, in what order, and what happens when it dies. Configurable at three
levels — **app**, **space**, **pane** — each overriding the one above. Everything here is
editable in the UI (Space editor → *Startup*, Pane editor → *Startup*, Settings → *Startup*),
from the CLI and over MCP.

## 1. App level — `[settings.startup]`

```toml
[settings.startup]
launch_with_windows = false     # register in HKCU\…\Run (per user, no admin)
start_minimized     = true      # to tray
on_app_start        = "autostart"   # nothing | autostart | restore
#   nothing   : open the window, start nothing
#   autostart : start spaces/panes marked autostart
#   restore   : start exactly what was running when the app last closed
on_app_close        = "ask"     # keep-running | stop-all | ask
#   keep-running : panes survive the window (detached processes / terminal host); the
#                  consoles in tabs keep running and come back in their tabs next time
#   ask          : asks when something runs; "Keep them running" does the same
# Consoles that were open when the PC restarted (or the window crashed) open again on the
# next start, whatever on_app_start says; Claude Code panes resume the session they had.
# A Claude Code pane without its own `agent.resume` also resumes its last session every time it
# starts (by its `/rename` name when unique in the folder, else by id).
startup_delay       = "0s"      # wait after login before starting anything
max_parallel_starts = 4         # avoid a CPU spike at login
```

## 2. Space level — `[spaces.startup]`

```toml
[[spaces]]
id = "my-game"
  [spaces.startup]
  autostart  = true            # start this space on app start (if on_app_start = autostart)
  on_open    = "autostart-panes" # when you open/focus the space: nothing | autostart-panes | all
  on_close   = "keep"          # keep | stop-servers | stop-all  (closing the space's view)
  order      = 10              # lower starts first among autostarted spaces
  delay      = "0s"            # wait before starting this space
  when       = { days = ["mon","tue","wed","thu","fri"], hours = "08:00-20:00" }  # optional window
  when_path_exists = '~\Projects\my-game'   # skip silently if the folder is gone (e.g. unplugged drive)
```

## 3. Pane level — `[spaces.panes.startup]`

```toml
  [[spaces.panes]]
  id = "api"
  kind = "server"
  command = ["npm", "start"]
    [spaces.panes.startup]
    autostart   = true          # start when its space starts
    delay       = "2s"
    depends_on  = ["db"]        # pane ids in the same space (or "space/pane")
    wait_for    = "ready"       # started | ready  — what "db" must reach first
    timeout     = "60s"         # give up waiting → mark failed, don't start
    ready       = { port = 3000 }          # or { url = "http://localhost:3000/health", status = 200 }
                                           # or { output = "listening on" }  # regex on output
                                           # or { delay = "5s" }
    restart     = "on-failure"  # never | on-failure | always
    restart_delay   = "2s"
    restart_backoff = 2.0       # delay ×2 each consecutive crash
    max_restarts    = 5         # within restart_window, then stop and mark failed
    restart_window  = "10m"
    stop_signal     = "ctrl-c"  # ctrl-c | ctrl-break | kill
    stop_timeout    = "10s"     # then kill the process tree
    pre_start       = ["npm", "install"]   # optional one-shot command, must exit 0
    notify          = ["crash", "ready"]   # toast on these events
```

Agent panes use the same block. Typical agent setup: `autostart = false` (open on demand) or
`autostart = true` with `agent.resume` so the session is waiting for you after login.

## 4. Order of operations

1. App starts → wait `startup_delay`.
2. Pick spaces: per `on_app_start`; filter by `when` / `when_path_exists`; sort by `order`.
3. For each space (after its `delay`): build the pane graph from `depends_on`
   (cycles are a validation error), start panes whose dependencies are satisfied,
   respecting `max_parallel_starts`.
4. A pane is **running** when the process is alive and **ready** when its `ready` check passes
   (no check = ready when running). Dependents wait for `wait_for`.
5. Crashes follow `restart` / backoff / `max_restarts`; the sidebar shows the state.

## 5. States

`stopped` · `waiting` (on deps/delay) · `starting` · `running` · `ready` · `restarting` ·
`exited (code)` · `failed (reason)`.
Shown as colored dots (theme tokens `status.*`), filterable in Ctrl+K, returned by
`agentdeck status --json` and the MCP `pane_status` tool.

## 6. Quick controls

- Sidebar/space header: ▶ start space · ■ stop space · ⟳ restart · toggle **autostart**.
- Per pane: ▶ ■ ⟳, toggle autostart, "start with dependencies".
- Ctrl+K actions: "start all autostart", "stop all servers", "restart failed".
- Tray menu: start/stop each space, quit (respecting `on_app_close`).

## 7. CLI / MCP

```
agentdeck start my-game            # whole space, honoring depends_on
agentdeck start my-game/api --no-deps
agentdeck stop --all --kind server
agentdeck autostart my-game on|off
agentdeck autostart my-game/api on|off
agentdeck set my-game/api startup.restart=always startup.max_restarts=10
```

MCP: `set_startup` (space or pane), `start_space`, `stop_space`, plus the pane tools.

## Attention

A console in the window that wants a look gets an orange dot on its tab and on its space in
the sidebar, until you look at it:

- an agent pane that worked (printed output) for a few seconds and went quiet: it finished and
  waits for your next prompt (once per prompt: after that, only once you've typed into it
  again; and not at all for programs that ring the bell or send their own notifications);
- a program that rang the terminal bell, or asked for a notification with its own message
  (OSC 9 / OSC 777, as Claude Code and other tools do): that message is what the
  Windows notification says;
- a program that reports its own status with OSC 7501 (`ESC ] 7501 ; state=blocked ESC \`,
  the open program status protocol): `blocked` = needs you; `working` / `done` / `idle` drive
  the spinner and the check on its tab instead of AgentDeck guessing from the output;
- a pane that ended, or stopped with an error;
- a pane that became ready (with `notify = ["ready"]`).

When AgentDeck is in the background, the taskbar button also flashes and a Windows
notification shows up: always for agents and the bell, and for other panes on the events listed
in their `notify` (`crash`, `exit`, `ready`). A tab that already has the orange dot doesn't
notify again until you've looked at it.

