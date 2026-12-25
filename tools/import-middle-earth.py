"""Import the Middle-earth palettes and halftone art. Never execute package code."""
import argparse
import json
from pathlib import Path
import re


def convert(theme, mode):
    def color(value):
        if not re.fullmatch(r"#[0-9a-fA-F]{6}", value):
            raise ValueError("Invalid color")
        return json.dumps(value)

    c = theme["colors"]
    source = "daylight" if mode == "light" else "midnight"
    lines = [f'extends = "{source}"', "[colors]"]
    for dest, key in dict(bg="chrome", bg_alt="canvas", surface="popover", border="border",
                          hover="hover", selected="selected", accent="accent", text_dim="muted",
                          text_muted="dim", button="selected", button_hover="hover", input="canvas").items():
        lines.append(f"{dest} = {color(c[key])}")
    lines.append("text = " + color(theme["foreground"]))
    for key, i in [("running", 2), ("waiting", 3), ("failed", 1)]:
        lines.append(f"{key} = {color(theme['ansi'][i])}")
    lines.append("[colors.terminal]")
    for key in ["background", "foreground", "cursor"]:
        lines.append(f"{key} = {color(theme[key])}")
    ansi = "black red green yellow blue magenta cyan white".split()
    for key, value in zip(ansi + ["bright_" + k for k in ansi], theme["ansi"], strict=True):
        lines.append(f"{key} = {color(value)}")
    return "\n".join(lines) + f'''
[layout]
quest_roster = true
quest_motion = true
terminal_opacity = 0.5
sidebar_width = 268
sidebar_row = 36
density = "compact"
tab_style = "underline"
spacing = 6
workspace_padding = 8
card_gap = 8
board_gap = 8
[shape]
radius_panel = 8
radius_button = 6
[artwork]
wallpaper = "quest-{mode}.png"
[font.mono]
size = 15
'''


def install(source, home):
    layout = json.loads((source / "layouts/middle-earth.json").read_text(encoding="utf8"))
    if layout["theme"] != {"light": "shire", "dark": "mordor"}:
        raise ValueError("Expected the Middle-earth layout")
    out = home / "themes"
    files = {out / "quest-LICENSE.txt": (source / "LICENSE").read_bytes()}
    for mode, name in layout["theme"].items():
        theme = json.loads((source / "themes" / f"{name}.json").read_text(encoding="utf8"))
        files[out / f"quest-{mode}.toml"] = convert(theme, mode).encode()
        files[out / "artwork" / f"quest-{mode}.png"] = (source / "backgrounds/middle-earth" / f"{mode}.png").read_bytes()
    if any(path.exists() for path in files):
        raise FileExistsError("Quest files already present. No changes made.")
    (out / "artwork").mkdir(parents=True, exist_ok=True)
    for path, data in files.items():
        with path.open("xb") as f:
            f.write(data)
        print(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("home", type=Path)
    args = parser.parse_args()
    install(args.source, args.home)
