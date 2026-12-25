# Herdr compatibility and remote telemetry

Proposed work on feature/configurable-workspace. Baseline commit 3c33b5a. All boxes remain open until verified. See [current package behavior](LAYOUT-PACKAGES.md).

## What completion means

Target the JavaScript interfaces Herdr exposes through gpui-kit, gpui-base and herdr. Record the tested Herdr release and package commits before claiming compatibility. Native Rust GPUI applications require a separate runtime decision. Report UI coverage, host services and live connection results separately. A successful import alone earns no behavior credit.

## 1. Establish the reference and test environment

- [ ] Pin the Herdr version, API declarations, theme sources and test fixtures. Use the isolated demo home and throwaway sessions. Leave the installed app untouched.
- [ ] Inventory imports, methods, event signatures, return values, lifecycle hooks and host commands. Map each to a specific test and one of verified, partial, unsupported or intentionally restricted. Count silent stubs as unsupported.
- [ ] Capture reference and AgentDeck screenshots using the same data, theme and scaling at 412 × 915, 800 × 540 and 1100 × 720 logical pixels. Include 100% and 150% display scaling.
- [ ] Reserve an authorized SSH test host, a disposable WSL distribution and a disposable Docker container. Record availability and OS versions. Keep credentials, hostnames and private paths outside Git.

Exit when a repeatable report lists every known API and every missing test. Run the next two tracks independently.

## 2. Implement and verify the UI bridge

- [ ] In layout-kit.js and layout_engine.rs, replace silent lifecycle stubs with working notification, task scheduling, cancellation, event propagation and cleanup. Test timers, promises, component unload and exceptions.
- [ ] Cover layout constraints, nested flex sizing, clipping, absolute positioning, alignment, per-corner rounding, text shaping, image tint, opacity, shadows and animation timing. Start with self_start and rounded_bl.
- [ ] Route wheel, pointer, keyboard, focus, drag, resize and input events to the correct component. Verify nested scrolling, IME composition, keyboard navigation, popup dismissal and focus restoration.
- [ ] Test cross-module dialogs, shared value updates and deletion, storage across reloads, host command responses and errors. Confirm package changes release old tasks and textures. Keep terminal input review and explicit host permissions.
- [ ] Exercise Middle-earth, Nightglass Phone, Pulse, a generic component override and an unseen package with no package-specific fixes. Compare screenshots and replay real input paths including inbox → session → composer → back, roster sorting, tab reorder and error recovery.

Exit when every supported declaration has passing behavior tests and every visual difference has a recorded disposition. Publish remaining restrictions. If egui cannot reproduce a required behavior, prototype a native GPUI host and compare it against the same fixtures before choosing a migration.

See [the handoff](HERDR-HANDOFF.md) for measured results and open work.

## 3. Collect real telemetry

- [ ] Define a shared sample with an opaque machine ID, scope, sample time, CPU percentage, memory used and total, disk free and total, units, age and error state. Distinguish host, WSL distribution and container limits. Unknown values stay unavailable.
- [ ] Reuse local sysstats.rs where appropriate. Add a collector per remote transport using validated settings from model.rs and launch.rs. Use fixed read-only probes owned by AgentDeck and existing transport credentials. Keep package-provided shell code out of the collector.
- [ ] Use one background poller per configured target across all panes. Start with a five-second interval, a ten-second timeout and bounded retries. Cancel on disconnect or removal. Display stale data after two missed intervals and show when it was last valid.
- [ ] Map samples into the Nightglass data format using its parser and units as fixtures. Its current pollStats calls exec with a shell script. Provide the equivalent result from the host collector. Test local, remote and mixed spaces, including identical host labels.
- [x] Add read-only MCP machine and sample queries, refresh and collection settings. Redact credentials, connection strings and terminal content. Document the schema in AI-INTERFACE.md and home_agents.md.

Exit when two panes on one machine share one collector, unavailable metrics never appear as zero, and the UI and MCP agree on the same timestamped sample.

## 4. Prove live connections

| Target | Required checks | Current result |
| --- | --- | --- |
| Local Windows | Compare against local counters, verify baseline UI responsiveness | Pending |
| SSH | Connect with an existing trusted identity, open two panes, disconnect and reconnect, verify host key or authentication failure handling | Untested |
| WSL | Start the chosen distribution, compare Linux counters and recover after shutdown | Untested |
| Docker | Compare container limits and filesystem scope, stop and restart the disposable container | Limits, disk, pause and recovery verified. Restart pending |

- [ ] For every transport, start, focus, edit and stop a test pane. Verify the correct destination and confirm unrelated sessions survive. Never auto-accept trust prompts.
- [ ] Compare synchronized CPU samples over 60 seconds and memory and disk readings against independent OS tools using the same scope. Proposed tolerances are five percentage points for average CPU and 5% for memory and disk. Investigate differences before accepting them.
- [ ] Exercise missing tools, unreachable hosts, permission denial, slow responses, malformed samples and network loss. Verify no UI stall, duplicate polling, leaked processes or credential output.
- [ ] Run a 30-minute mixed-session test with repeated theme switches. Record frame times, CPU, memory, active tasks and polling counts against the baseline. Keep blocked transports marked untested.

## 5. Release decision

- [ ] Run cargo fmt --check, cargo clippy --all-targets -- -D warnings and cargo test. Archive sanitized per-version API coverage, screenshots, input replays and machine test results.
- [ ] Update the manual, MCP docs and handoff. Report exactly which layouts, operating systems and transports passed. Reserve the full compatibility claim for a complete, versioned matrix with no unresolved required APIs. Keep release and deployment separate from verification.
