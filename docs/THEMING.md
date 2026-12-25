# Theming

> Status: **implemented**. Terminal colors are used by the consoles inside the window.

Every visual of the window is a **token** in a theme file. Themes live in
`Documents\AgentDeck\themes\<name>.toml` and reload live when saved. Built-in themes:
`midnight` (default), `daylight`, `ember`, `forest`, `neon` (80s synthwave), `high-contrast`. They are read-only; a file
with the same name overrides one, or make your own copy.

Three ways to change the look:

- **Theme editor** in the window (🎨 Theme): every token with a color picker or slider, previewed
  live on the whole window; *Save & use* writes the file and switches to it.
- **CLI**: `agentdeck theme list | use <name> | new <name> --from <name> | set <token>=<value>… | show`
  e.g. `agentdeck theme set colors.accent=#FF7A1A shape.radius_panel=12 font.ui.family="Segoe UI"`.
- **The file**: edit it by hand (or let an AI do it); the window picks it up within a second.
  The full list of tokens is `schema\theme.schema.json` next to your config.

## Workspace gallery

Open Theme and choose a preset in Workspace gallery. Preview changes live, then save a custom copy or close to discard. The built-ins also include desktop-98 (classic teal), outrun (violet sunset), mission-control (phosphor circuits), blueprint (drafting grid), soda-pop (pink confetti) and lunar (orbital rings).

Under [layout], tab_style accepts pill, underline or block. pattern accepts plain, horizon, circuit, blueprint, confetti or orbit. Set pattern_strength from 0 to 1 and pattern_scale from 0.5 to 3. workspace_padding controls horizontal inset (0 to 48). card_gap and board_gap range from 0 to 32. The artwork sits behind the workspace, so opaque terminals cover it.

## Example

Only set what differs; everything else comes from `extends` (or `midnight`).

```toml
extends = "ember"

[colors]
accent    = "#FF66AA"
selection = "#FF66AA55"     # alpha allowed

[font]
ui   = { family = "Segoe UI", size = 15 }       # installed fonts by name, or file = "C:\\path\\font.ttf"
mono = { family = "Cascadia Code", size = 17 }

[shape]
radius_panel = 14
border_width = 1.5

[layout]
density = "compact"          # compact | comfortable | spacious
sidebar_width = 240

[window]
opacity = 0.92               # see-through; applies after restarting the app
```

## Tokens

| Group | Tokens |
|---|---|
| `colors` | `bg` (outer frame: top bar and sidebar), `bg_alt` (the rounded content panel; a terminal whose background equals `bg` is drawn on it), `surface` (cards), `input`, `border`, `hover`, `selected`, `text`, `text_dim`, `text_muted`, `accent`, `selection`, `button`, `button_hover`, `running`, `waiting`, `stopped`, `failed` |
| `colors.terminal` | `foreground`, `background`, `cursor`, the 8 ANSI colors and their `bright_*` versions |
| `font` | `ui` and `mono` (`family`, `size`, optional `file`), `heading_scale`, `ligatures` |
| `shape` | `radius_window`, `radius_panel`, `radius_button`, `border_width`, `shadow` (`blur`, `offset`, `color`) |
| `layout` | `sidebar_width`, `editor_width`, `sidebar_row`, `density` (`compact` = smaller text and tighter frame, `comfortable` = default, `spacious` = bigger and roomier), `spacing` (`tab_style` is ignored) |
| `window` | `opacity`, `zoom`, `glass`, `glass_opacity`, `diffusion`, `christmas_lights`, `decoration`, `blink_lights`, `light_brightness` |
| top level | `name`, `extends` (`dark` is ignored: dark or light comes from `colors.bg`) |

Set both `window.glass` and `window.christmas_lights` to true for holiday lights.
Choose `garland` (default), `icicles`, `stars`, `baubles`, `snowflakes`, `lanterns`
or `bells` for `window.decoration`. Glass opacity, diffusion and brightness use
percentages from 0 to 100. The same range applies to these `window` fields.

| Setting | Effect |
| --- | --- |
| `hover_opacity` | Hover tint for Spaces, action buttons, toolbar icons, Overview cards and terminal panes |
| `button_opacity` | Glass button tint strength |
| `glass_reflection` | Top highlights on cards and buttons |
| `button_shadow`, `card_shadow` | Shadow strength |
| `button_border`, `card_border` | Outline strength, off at zero |
| `card_glow` | Accent on card hover, off at zero |

Set `window.blink_lights` to false for steady lights.

Colors are `#RRGGBB` or `#RRGGBBAA`. Sizes are checked against sensible ranges; an invalid theme
is not applied and the window says why.

## Per-space and per-pane colors

A space's `color` tints its sidebar entry, tab bar underline and pane borders; a pane's
`color` overrides it for its own tab. 


## Console font and size

Theme > Console sets the font and size of every console (`font.mono`). A pane can use its own size
(pane editor > Console size > own size), or `agentdeck set <space>/<pane> font_size=16`.

### Sidebar scenes

Set layout.scene to off, skyline, saturn, peaks, radar, arcade or beach. Artwork fits the free space below the list and hides when there is no room. Enable layout.comic_cards for ink outlines and hard shadows on overview cards and the active space.

### Workspace controls over MCP

Call `list_themes`, then `use_theme` with a name such as mission-control, lunar, blueprint, desktop-98, outrun or soda-pop. Read `get_theme_tokens` and send only changes to `set_theme_tokens`. For example:

```json
{"tokens":["layout.sidebar_right=true","layout.editor_left=true","layout.status_position=top","layout.scene=saturn","layout.pattern=orbit","layout.pattern_strength=0.25","layout.pattern_scale=1.2","layout.comic_cards=true","layout.tab_style=underline","layout.card_gap=10","layout.board_gap=8","layout.workspace_padding=20"]}
```

The global settings.bottom_bar switch must be on for top or bottom placement. Choose hidden to suppress it just for this theme. Close unsaved previews first. Read back tokens.layout to verify.

### Desktop and images

Copy the contents of examples/alpine/themes into the themes folder of a preview home. Select alpine-silver. In Theme > Desktop and images, enter filenames from themes/artwork. Use PNG, JPG, JPEG or standalone SVG files with lowercase extensions. Use letters, digits, hyphens, underscores and dots. Maximum 12 MB, 4096 pixels per side and 8.5 million pixels. SVG references to other images are disabled. Clear a field to use the default. Change filenames when replacing cached art.

With a positive margin the wallpaper surrounds the workspace. At zero it fills the workspace behind cards. Terminals remain opaque. Sidebar and wallpaper share zoom, position and blur. Opacity affects both and the toolbar. Folder and pane icons remain opaque. Desktop mode adds menus, a list of open sessions and title strips for split panes.

### Wayfarers import

Use Python 3.10+ with a checkout of [herdr-middle-earth](https://github.com/joaovitorwoliveira/herdr-middle-earth). The adapter reads its layout metadata, two palettes, two halftone backdrops and MIT notice. It never executes scripts, installs provider hooks or copies characters or sounds.

    python tools/import-middle-earth.py target/middle-source target/quest-demo

With AGENTDECK_HOME pointing to the destination, use agentdeck theme use quest-light or agentdeck theme use quest-dark. Existing imported files are protected from overwrites. The checkout can be kept separately. It is unnecessary at runtime.

Under [layout], quest_roster defaults to false, quest_motion defaults to true and terminal_opacity defaults to 1.0 (range 0.25 to 1). This last control affects the terminal base fill. Explicit cell backgrounds and text retain their contrast.
