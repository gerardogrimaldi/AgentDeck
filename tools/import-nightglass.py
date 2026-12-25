"""Import the Nightglass Phone palettes into a specified AgentDeck home. Data only."""
import argparse
import json
from pathlib import Path
import re


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def convert(theme, dark):
    def color(value):
        if not re.fullmatch(r"#[0-9a-fA-F]{6}", value):
            raise ValueError("Unexpected color")
        return json.dumps(value)

    palette = theme["colors"]
    keys = dict(bg="canvas", bg_alt="surface", surface="surface", text="foreground",
                text_dim="muted", text_muted="muted", button="raised", button_hover="hover",
                running="working", waiting="blocked", failed="blocked", stopped="idle")
    lines = ['extends = "midnight"' if dark else 'extends = "daylight"', '[colors]']
    for key in ["accent", "hover", "border", "selected", "input", *keys]:
        lines.append(f"{key} = {color(palette[keys.get(key, key)])}")
    lines.append("[colors.terminal]")
    for key in ["foreground", "background", "cursor"]:
        lines.append(f"{key} = {color(theme[key])}")
    ansi = "black red green yellow blue magenta cyan white".split()
    for key, value in zip(ansi + ["bright_" + k for k in ansi], theme["ansi"], strict=True):
        lines.append(f"{key} = {color(value)}")
    return "\n".join(lines) + """
[layout]
phone_inbox = true
spacing = 6
density = "compact"
[shape]
radius_panel = 14
radius_button = 12
[font.ui]
size = 16
[font.mono]
size = 13
"""


def install(source, home):
    layout = read(source / "layouts/nightglass-phone.json")
    if layout["title"] != "Nightglass Phone" or "nightglass-phone" not in json.dumps(layout["children"]):
        raise ValueError("Expected the Nightglass Phone inbox layout")
    out = home / "themes"
    files = {}
    for mode in ["dark", "light"]:
        name = layout["theme"][mode]
        if not re.fullmatch(r"[a-z0-9-]+", name):
            raise ValueError("Invalid theme name")
        data = read(source / "themes" / (name + ".json"))
        files[out / f"nightglass-phone-{mode}.toml"] = convert(data, mode == "dark")
    files[out / "nightglass-phone-LICENSE.txt"] = (source.parent / "LICENSE").read_text(encoding="utf8")
    if any(path.exists() for path in files):
        raise FileExistsError("Nightglass files already present. No changes made.")
    out.mkdir(parents=True, exist_ok=True)
    for path, text in files.items():
        with path.open("x", encoding="utf8") as f:
            f.write(text)
        print(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("home", type=Path)
    args = parser.parse_args()
    install(args.source, args.home)
