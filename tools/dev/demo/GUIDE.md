# Demo: the small features

A sandbox for trying the new bits without touching your real AgentDeck, its config, or any
real agent account. The Claude and Codex panes here are **fakes**: they print a pretend
answer and write token lines the way the real ones do. Nothing is sent anywhere.

## What's new

1. **Codex in the bottom bar**: model, context meter, tokens, and **plan use** (how much of
   the 5-hour and weekly limits is used; amber past 80 %). Codex shows plan use, not dollars.
2. **Each part of the bar on or off**: Settings → Consoles (context, tokens, dollars, plan
   use, git, today, CPU / memory).
3. **Tokens-only mode**: turn **dollars** off and the bar and the Spending card count tokens
   instead (for subscriptions).
4. **CPU / memory history**: hover over the CPU numbers (a console's, or the PC's on the
   right) for a chart of the last two minutes.
5. **Restart from the command line**: `agentdeck console start` on a tab whose console ended
   now switches that tab to the new console.
6. **Docker panes**: Edit pane → Runs on → **Docker** (a running container; `docker exec`).
   Discover lists running containers too.
7. Also: the bottom bar never overlaps itself on a narrow window (the least important parts
   go first), and `agentdeck console start … | something` no longer hangs.

Newest (v0.1.44 and after):

- **Middle click closes a tab**, like the ×.
- **A closing tab shows it**: *closing…* with a spinner on the tab, and its console greyed
  out with "Closing…" until the program has ended.
- **One agent meter**: the bottom bar's meter shows the 5-hour window, the week or the
  context; a click rolls it up to the next (and remembers it), hovering shows a card with
  all three and when each resets. The fake Claude hands
  its numbers to `agentdeck statusline` after each answer, as real Claude does.

## Start it

Needs a build first (`cargo build` in the repo). Then, in PowerShell from the repo folder:

```powershell
powershell -ExecutionPolicy Bypass -File tools\dev\demo\demo.ps1
```

It opens the test window with a **Demo** space: *Claude (fake)*, *Codex (fake)*, *busy*,
*short job* and *shell*. The demo lives in `%TEMP%\agentdeck-demo`.

## Try it

1. **Codex numbers.** Open *Codex (fake)*, click in it, type anything, press Enter. Do it a
   few times. The bottom bar shows `gpt-demo`, a token button, **Plan 5h …% · week …%**
   and the context meter. Keep going: past 80 % the plan turns amber.
2. **Claude numbers.** Same in *Claude (fake)*: the bar shows *Opus 5.5*, the cost of the
   session and **Today $…** on the right. (It will type `/color purple` by itself once: that
   is the color sync, harmless here.)
3. **Spending card.** Click the cost or token button: both agents in one list.
4. **Tokens-only.** Settings (gear, bottom left) → Consoles → untick **dollars**. The
   button now says *… tokens today*, the right side *Today … tokens*, the card counts tokens.
   Untick other parts and watch them go. Tick them back.
5. **History.** Open *busy* (it works 6 s, rests 6 s). Hover over **CPU … %** next to its
   name, then over the PC's **CPU … · RAM …** on the right: a line for CPU, a filled area
   for memory, the last two minutes.
6. **Narrow window.** Make the window narrower: the bar drops the token count first, then
   the context meter, then the weekly plan figure, and never runs into the right side.
7. **Restart from the command line.** Start *short job* (it ends after 3 s). Then, in a
   PowerShell window:

   ```powershell
   $env:AGENTDECK_HOME = "$env:TEMP\agentdeck-demo\home"
   .\target\debug\agentdeck.exe console start demo/short
   ```

   The tab comes back to life and the sidebar says *restarted from the command line*.
8. **Docker** (needs Docker Desktop running). Start a container, for example
   `docker run -d --name agentdeck-demo alpine sleep 3600` (it downloads the small alpine image if you don't have it), then Edit pane on *shell* →
   Where → Runs on → **Docker** → pick `agentdeck-demo` → Save → start it: a shell inside
   the container. Or Ctrl+K → Discover: the container is listed under SSH / WSL / Docker.
   Remove it afterwards with `docker rm -f agentdeck-demo`.

## Try the newest

1. **Agent meter.** Open *Claude (fake)*, type anything, press Enter (twice or more: the
   numbers go up). The meter at the bottom shows **5h**. Click it: it rolls up to **Week**,
   then **Context**, then back. Hover it: a card shows all three and "resets in …".
   Close and reopen the demo: it shows what you picked last. Same in *Codex (fake)*.
   The cost chip next to it shows *this session*; click it to roll to *today* (and back);
   hover it for the spending list. The meter's card shows both prices too.
2. **Middle click.** Middle-click the *shell* or *busy* tab: it says *closing…* with a
   spinner, its console greys out, then the tab goes. Middle-click on *Overview* does nothing.

## Stop it

Close the window (choose *stop everything* if asked), or from the repo folder:

```powershell
powershell -ExecutionPolicy Bypass -File tools\dev\stop-test.ps1 -DevHome "$env:TEMP\agentdeck-demo\home"
```

That stops only programs started from this repo's `target` folder; your installed AgentDeck
is not touched. To start over, delete the `%TEMP%\agentdeck-demo` folder.
