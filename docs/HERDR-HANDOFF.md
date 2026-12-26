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
- Still open from the review: reuse sysstats.rs for the local sample instead of a second sampler, back off on unreachable targets instead of retrying every 5 s, installing from GitHub assumes a main branch, the Docker probe needs cgroup v2, and long lines in layout_engine.rs that rustfmt skips.

## Resume here

1. Add fixtures for mixed spaces, disabled targets, retries and stale Nightglass rendering. Check which machine each inactive tab belongs to. Compare loaded Windows and Linux samples and run the 30 minute layout switching soak. Verify restart while the same GUI remains open.
2. Run the SSH and WSL rows only with a trusted test destination and independent distro. Neither is available yet. Keep strict host checking.
3. Implement and test Popup, notifications, badge handling, knownAgents and cross-module behavior. Both reference packages import appHome. Nightglass also references fs/promises. Preserve isolation and design a package-scoped store before enabling any path access. Leave arbitrary exec restricted. Expand inventory to map methods to fixtures and compare the screenshot matrix in the plan before claiming GPUI parity.
