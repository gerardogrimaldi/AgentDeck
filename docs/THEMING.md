# Theming

> Status: **design**.

Every visual of the window is a **token** in a theme file. Themes live in
`Documents\AgentDeck\themes\<name>.toml`, reload live when saved, and can be edited in
the built-in theme editor (with live preview). Built-in themes are read-only; duplicate
one to customize it.

## Example

```toml
name    = "midnight"
extends = "dark"            # optional: inherit everything not set here

[colors]
bg          = "#0F1117"
bg_alt      = "#161925"
surface     = "#1C2030"
border      = "#2A2F45"
text        = "#E6E8F0"
text_muted  = "#8A90A8"
accent      = "#8B7CF6"
selection   = "#8B7CF640"
running     = "#3DDC97"
idle        = "#F5C04A"
failed      = "#FF5C7A"

[colors.terminal]           # the 16 ANSI colors + fg/bg/cursor of embedded terminals
foreground = "#E6E8F0"
background = "#0F1117"
cursor     = "#8B7CF6"
black = "#1C2030"   red = "#FF5C7A"   green = "#3DDC97"   yellow = "#F5C04A"
blue  = "#5AA9FF"   magenta = "#C78BFF" cyan = "#4FD6E6"  white  = "#E6E8F0"
# bright_* variants…

[font]
ui   = { family = "Inter", size = 14 }
mono = { family = "Cascadia Code", size = 13, ligatures = false }

[shape]
radius_window = 10
radius_panel  = 8
radius_button = 6
border_width  = 1
shadow        = { blur = 18, offset = [0, 6], color = "#00000066" }

[layout]
sidebar_width = 260
tab_style     = "pill"      # pill | underline | block
density       = "comfortable" # compact | comfortable | spacious
spacing       = 8

[window]
opacity  = 1.0              # 0.6 – 1.0
blur     = false            # Windows acrylic/mica when available
titlebar = "custom"         # custom | native
```

## Per-space and per-pane colors

A space's `color` tints its sidebar entry, tab bar underline and pane borders; a pane's
`color` overrides it for its own tab. Tokens can reference them: `accent = "space"`.

## Token reference

The authoritative list is `schema\theme.schema.json` (generated). The theme editor shows
every token grouped as above, with a color picker / slider for each.
