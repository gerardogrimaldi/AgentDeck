# Configurable AgentDeck workspace

Design plan for v0.1.62 (70f2ff8). Keep Classic as the default. Build a second preset called Compact and let people duplicate either one.

## Target layout

    Spaces   +  |  Claude  |  Codex  |  Shell  | +       Files  Changes
    Project A   |-----------------------------------------------------
      Claude    |                            | Files / Changes       x
      Codex     |      Live terminals        |
    Project B   |      and split panes       |   Optional inspector
      Shell     |                            |
    Settings    |-----------------------------------------------------

Start Compact with a resizable 265 px sidebar, a single tab strip, flat dark surfaces, small status dots, a quiet selected row and a collapsed inspector. Use the theme accent for focus. Avoid a second header above the terminals. Keep glass, seasonal decorations and card view independently selectable.

Herdr's installed main.json separates spaces, agents, tabs, work area and files/changes. It declares options for pane gaps, sidebar controls, space marks and helpers. Its shared settings store widths separately. Use those concepts with native AgentDeck widgets. No external source or assets are required.

## Build order

1. **First playable preview.** In agentdeck-core add a versioned WorkspaceLayout with named regions. In agentdeck-app/src/main.rs extract panel placement from the hardcoded egui panel sequence. Keep chrome.rs and space_view.rs responsible for drawing the existing controls. Ship Classic and Compact. Switch presets while a terminal is running and verify the same process, scrollback, focus and split tree survive.
2. **Layout editor.** Add Settings > Workspace with a live preview, Apply, Cancel, Duplicate and Restore Classic. Let users move the sidebar left/right, resize or hide it, reorder Spaces and Agents, choose tab placement, toggle labels, footer, helpers and action buttons, and adjust pane gaps (0/4/8/12 px or custom). Provide a keyboard command to restore Classic even with all navigation hidden.
3. **Reusable panels.** Extend named regions into rows, columns, stacks and tabs with stable IDs. Register native Spaces, Agents, Terminal, Overview, Files, Changes and Tasks views. Reuse existing Git and file actions where available. Allow dragging views between docks and saving per-space overrides. Preserve one terminal host. Collapse the inspector first on narrow windows.
4. **Appearance.** Extend the existing theme editor and TOML tokens for row height, padding, typography, icons, active and inactive tabs, hover, borders, opacity and shadows. Keep terminal ANSI colors independent. Add contrast previews for selected, focused and disabled states.
5. **Files and automation.** Store layouts under the AgentDeck config root in layouts/<name>.toml. Separate transient sizes, selected tabs and collapsed state from shareable layout files. Resolve built-in defaults, user preset and space override in that order. Use one validator for UI, hot reload, CLI and MCP list/get/validate/preview/apply/reset. Limit imports to known widgets and registered UI actions. Never execute commands on import. Save atomically and retain the last valid layout on error.
6. **Verification.** Test old configs, invalid IDs, duplicate terminal hosts, missing panels, reload during typing, restart persistence, keyboard navigation and 100/150/200 percent DPI. Compare Classic and Compact screenshots at laptop and desktop sizes. Measure idle CPU and memory with the same sessions. Use an isolated preview home and leave the live installation running.
