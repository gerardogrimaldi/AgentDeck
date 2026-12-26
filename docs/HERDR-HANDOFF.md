# Compatibility handoff

Working branch feature/configurable-workspace. Start with [the plan](HERDR-COMPATIBILITY-PLAN.md) and [the package runtime](LAYOUT-PACKAGES.md). Never touch the installed app or the live MCP home. All experiments use the debug CLI with AGENTDECK_HOME pointing at an isolated target directory. Never commit local homes, downloaded layouts, upstream declarations, screenshots or host details.

Baseline 3c33b5a supports QuickJS views, dialogs, input review and remote pane controls. Plan recorded in 805f196. Local reference Herdr 0.1.21 and gpui-shell 0.7.1. No independent WSL test distro or trusted SSH target identified. Docker Desktop was started for a temporary network-isolated Docker test. No external host was contacted for telemetry.

Work in progress. Update this file with exact test evidence and remaining gaps at each checkpoint.
## Implementation checkpoint

- Core telemetry.rs and telemetry.sh own target identity, opt-in flags, system counters, the fixed Linux probe and MCP report. App monitor.rs polls up to eight targets with oldest first scheduling and cancellation on removal or disable. layout_engine.rs exposes Machines and Nightglass stats. CLI mcp.rs exposes the three tools in AI-INTERFACE.md.
- The JS keys() export now reports AgentDeck global actions and configured shortcuts. A QuickJS test changes bindings between snapshots. Herdr-specific action aliases still need mapping.
- Recreate the inventory at the repository root using the npm instruction in tools/herdr-inventory.cjs and run node tools/herdr-inventory.cjs with the Herdr declaration directory followed by package roots for Middle-earth, Nightglass Phone and examples/pulse. The local output is target/compat/inventory.json. Keep it ignored. The reference contained 3484 kit, 312 base and 174 Herdr declarations including types and overloads. Package scans found 32, 36 and 7 named imports respectively. These are discovery counts. The comparison checks literal bridge exports, including imports in optional modules, and cannot establish behavior.
- Cargo fmt, Clippy with warnings denied, 265 tests and both debug builds passed on Windows. Test-only Docker containers removed. Docker Desktop left running.

## Live validation

Two isolated Docker panes opened two shells and resolved to a single machine alongside Windows. MCP showed a 128 MiB memory limit matching memory.max, half a CPU per cpu.max and root disk values matching df -Pk after correcting reversed disk fields. The Windows system drive total and free bytes matched Get-PSDrive. Pausing Docker retained the last sample with failed and stale flags while Windows kept updating. Unpausing restored fresh values. Disabling via isolated MCP removed the reading from the report.

A second disposable container under the same name produced 13 distinct readings over about 60 seconds. At idle the mean was 0.66 percent of quota vs 1.28 percent from the change in cpu.stat usage_usec divided by elapsed microseconds and quota fraction. Sampling windows differ. Repeat under load. A hard container stop left test supervisors waiting to restart. Use the isolated CLI stop command with --force for those test panes before rebuilding on Windows. Confirm the isolated state/host.json PID and executable path before stopping its debug host.

## Review fixes

- Sampling now runs only while a layout package is active, a remote target is enabled or an MCP refresh is queued. Previously it never stopped once the telemetry folder existed.
- WSL targets are probed only while their distro is running. wsl.exe -d would otherwise start a shut-down distro and keep it up.
- set_machine_telemetry needs confirm: true to enable.
- Failing targets back off: 10, 20, 40, then 60 s between tries.
- The Docker probe reports CPU and memory as unknown without cgroup v2 files instead of failing. Checked in throwaway containers made from a local image with no network: limited, unlimited, missing cgroup files and Linux mode.
- GitHub repo URLs install from the default branch (codeload zip/HEAD).
- The script snapshot is js_snapshot() with tested helpers. The installer window and script boot are formatted again. Only the JS string constants and tests still have long lines.
- Not done: reusing sysstats.rs for the local sample. Sampling now only runs while something uses it, so the second sampler costs little. Revisit if both run together often.

## Bridge checkpoint

- Promise jobs were never executed before, so async package code never ran. Script::update now drains the job queue before each render (run_jobs) and renders again soon while jobs are pending.
- Implemented: cx.notify, cx.spawn, notify (window message line, rate limited), setBadge (Layouts menu), knownAgents (local only), appHome (null), fs/promises (rejects), Popup (partial: clipped layer), border_1/border_2, bottom(), and right/bottom/negative offsets for absolute layers. machines() entries have state connected or disconnected (an open session on that machine).
- Unknown builder methods are reported as unsupported instead of throwing. This fixed Realms when a space has a remote machine (it called border_1).
- Test every installed package headlessly: AGENTDECK_LAYOUT_HOME=<demo home> cargo test -p agentdeck-app installed_packages -- --ignored --nocapture. With target/layouts-demo, all 10 scripts of Pulse, Middle-earth and Nightglass Phone render twice with a mixed local and Docker snapshot. Before this checkpoint, the main Nightglass module failed to load (no Popup export) and Realms threw.
- Docker under load: a throwaway container (local image, no network, 0.5 CPU, busy loop) gave probe readings of 94.2 to 96.6 percent of quota against 97.9 to 100.8 percent from cpu.stat deltas taken around each probe. The averages were 95.4 vs 99.8, a 4.5 point gap, inside the proposed 5 point tolerance. The probe reads consistently low, so investigate (its 1 s window vs CFS throttling periods) before tightening. Windows under load is still to compare.
- Screenshots: PrintWindow returned white or black for both this build and the previous one in this session (probably a locked screen). Take the visual comparison with the screen unlocked.

## Live test round with the user (Dec 25)

Driven in target/layouts-demo with screenshots of the demo window only (PrintWindow works while the screen is unlocked). Fixed in the renderer or bridge, never in a package:
- Monospace text was measured in the proportional font, which cut chips (Nightglass task-N labels). Only fixed-width family names draw monospace now.
- h_full rows were one text line tall, and vertical centering guessed child heights. The Nightglass detail bar was top-aligned. Now centered on measured heights.
- A fixed-height row with a border grew by the border width, so the composer was clipped. The layout area also keeps an 8 px bottom inset.
- InputState submit on Enter. Input events count as the person's actions. Focus and blur no longer overwrite text a script restored.
- hc send resolves when the person chooses Send (code 0) or Cancel in the review window. It used to report failure immediately. Verified live: Enter opened the review, Cancel ran nothing and the package restored the text.
- localStorage persists per layout and block under state/layout-storage. keys() adds app.palette in Herdr spelling. Middle-earth now shows "Ctrl+K commands".
- Checked visually: Nightglass inbox, roster and detail. Middle-earth sidebar, cards, tabs, terminal and status bar. Pulse splits, cards and status bar. The Nightglass rings have no tooltips upstream either; details are in its tap popover.

Second round, same day:
- Machines: a throwaway container (deck-demo-box, no network, 0.5 CPU, 256 MB) as a Docker pane in the demo's River space. The opt-in checkbox started sampling, and the readings matched its limits. Start ran docker exec in it. Stop, Focus and the machine filter worked.
- Fixed: machines are shown by readable name (container, distro or SSH host without the user; MCP keeps opaque ids). The Machines window opens below the button bar. hc machine ls answers read-only, so Realms no longer shows a running machine as "asleep". Herdr built-in icons are drawn from AgentDeck's own SVGs instead of text stand-ins.
- Layout switching from the Layouts menu, the Overview tab and an 800 × 540 window at 150% scaling: all three layouts fit. Tab strips scroll sideways. Middle-earth ages persist across window restarts (1m and 2m after a restart).
- Clean up after testing: docker rm -f deck-demo-box and agentdeck rm river/box --yes with AGENTDECK_HOME set to the demo home.

Still to test: sessions that outlive a window restart, which need the host mode, and SSH and WSL with trusted test targets.

## Theme comparison with Herdr (github.com/herdrdev/herdr, Dec 5 2026, Apache-2.0)

That repo is Herdr's terminal runtime. The desktop app's layout packages and their themes/*.json palettes are not in it.
- Herdr: 18 built-in palettes compiled in (catppuccin, tokyo-night, dracula, nord, gruvbox, one, solarized, kanagawa, rose-pine, vesper, with light variants), name aliases and typo diagnostics. 19 color tokens and nothing else. [theme] name plus [theme.custom] per-token overrides, with separate light and dark override sets. auto_switch follows the host terminal's light or dark appearance (OSC 11, DEC 997) between dark_name and light_name. A "terminal" theme inherits the host terminal's colors. Accent text uses a contrast ratio.
- AgentDeck: themes are TOML files with extends, plus built-ins and presets. About 115 tokens: colors including the 16 terminal colors, fonts, shape, layout, window effects and artwork. Theme editor with live preview, CLI theme commands, MCP get/set_theme_tokens and a JSON schema. Dark or light comes from colors.bg. Nothing follows the Windows light or dark setting.
- Worth taking from Herdr: switching between a dark and a light theme with the Windows app mode, a bigger catalog of well-known palettes (check each palette's license and credit it), and aliases with "did you mean" for unknown theme names.
- Done: theme() in the bridge also answers Herdr's names (ansi0 to ansi15, background, raised, popover, unknown, accent_foreground). Middle-earth and Nightglass read them and used to get undefined.

## Resume here

1. Done: fixtures for mixed spaces, disabled and removed targets, retries (backoff), stale and failed samples, and the machine of inactive spaces. Still open: compare loaded Windows samples (Docker under load is done), run the 30 minute layout switching soak, and verify a restart while the same GUI stays open.
2. Run the SSH and WSL rows only with a trusted test destination and independent distro. Neither is available yet. Keep strict host checking.
3. Mostly done (see Bridge checkpoint). Still open: notification actions and timeouts, unclipped Popup, and cross-module behavior beyond dialogs and shared values. Both reference packages import appHome. Nightglass also references fs/promises. Preserve isolation and design a package-scoped store before enabling any path access. Leave arbitrary exec restricted. Expand inventory to map methods to fixtures and compare the screenshot matrix in the plan before claiming GPUI parity.
