# Nightglass Phone handoff

Branch `feature/configurable-workspace` starts this task at 215a878. The installed AgentDeck is the user's live workspace. Never touch its MCP config or processes. For Nightglass use the local CLI under target/debug with AGENTDECK_HOME set to a dedicated demo directory. Alpine Silver runs separately with target/Alpine.bat.

The request links https://github.com/PickleHik3/herdr-nightglass/tree/main/nightglass-phone at 168e6f982db31f2a89cc61de1213943442e5740d. Local reference in target/nightglass-source/nightglass-phone. Read the recipe, layout and themes. The local Herdr AGENTS.md section on third-party layouts requires inspecting every file, disclosure, avoiding overwrites, mod checks and switching in Herdr. No Herdr install has been attempted. The original JS mods use Herdr's GPUI, hc, shell, ADB and SSH APIs. Never execute them as an AgentDeck theme.

Scope is the isolated AgentDeck demo. Both palettes passed an MCP readback using the separate preview home. Preserve both existing demos. No universal JS runtime or emulator support is implied.

## Implementation and reproduction

The demo uses target/Nightglass.bat, target/phone-demo and target/debug/agentdeck-app.exe. The launcher starts six local PowerShell consoles grouped into three spaces. It contains no live Claude or Codex sessions. The sample config is isolated from the installed app. The launcher and demo home are ignored build outputs.

For a fresh home with Python 3.10 or newer, run the following from the repo root after cloning the package as described above. Use a separate scratch home, then configure its spaces. The importer refuses to overwrite existing files and copies the MIT notice.

    python tools/import-nightglass.py target/nightglass-source/nightglass-phone target/phone-demo
    $env:AGENTDECK_HOME = (Resolve-Path target/phone-demo).Path
    target/debug/agentdeck.exe theme use nightglass-phone-dark
    target/debug/agentdeck-app.exe

The importer recognizes this recipe only. It converts both palettes including the terminal colors. The native renderer lives in crates/agentdeck-app/src/phone.rs. It reads the app inbox, groups by space, supports local running and attention filters, search, opening a terminal and sending a message. Files opens the pane folder. Changes goes to the desktop Git view. Use the gear menu there to return. A phone theme sets layout.phone_inbox. The demo MCP server accepts use_theme with nightglass-phone-light and nightglass-phone-dark.

Remaining gaps include remote machine tiles, emulator leases, usage rings, one-tap approvals, mobile Git sheets and a general layout interpreter. Never auto-answer a permission request. Check actual input and tab switching manually before release.

## Middle-earth review

Reference https://github.com/joaovitorwoliveira/herdr-middle-earth/blob/main/RECIPE.md at 3f6555744eae65e40359bdc435d8447cf224f79a. Local checkout in target/middle-source. Review only. No installer, mods, sounds or usage commands have run.

The recipe uses a 268 px sidebar, project emblems, two halftone backdrops, translucent terminals and a status strip. Agent avatars retain their identity across restarts. A future native adaptation could use original pixel characters with a stable mapping from pane IDs, a working animation, slower idle movement, an attention badge and a completed badge. Map these to the existing Inbox states. Keep the mapping outside shareable themes. Stop repainting hidden rows. Add a reduced motion setting. Expose the avatar options through theme tokens. The original recipe polls provider CLIs for limits and uses platform notification programs. Keep those separate from a visual import. Its Windows recipe uses in-app toasts.
