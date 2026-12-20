# Settings cog design instructions

The cog is drawn once, by `paint_cog` in `crates/agentdeck-app/src/chrome.rs`. The main settings cog (`gear_button`) and the gear on a space row (`paint_gear`) both use it, so they always look the same. Change the design there; leave all button behavior unchanged.

- Use a solid, filled cog, not a thin outline.
- Give it one larger central hole. Do not add a second ring or a double hole.
- Keep eight short, chunky teeth with gently rounded outer corners.
- Keep the existing button size, hit area, theme colors, and hover behavior.
- Keep the center transparent, including on hover; create the hole in the geometry rather than painting over it with a background color.
- Check the result in the actual app at normal size and while hovering. Do not rely only on enlarged mockups.

Before delivering a change, follow `docs/BUILDING.md` and run the applicable formatting and build checks. Review the freshly built app without interrupting existing sessions or overwriting an installed binary unexpectedly.
