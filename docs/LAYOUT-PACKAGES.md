# Layout packages

## Try one

1. Open the gear menu, then Layouts and Install layout. An active package also has a Layouts menu at the top.
2. Enter the layout filename without its extension. Choose a package folder, ZIP, standalone JSON file or paste a GitHub URL. For the bundled example use name `pulse` and select the whole [Pulse folder](../examples/pulse). Selecting its raw JSON alone omits the JS.
3. Install without activating. Review the component report and source before selecting the package under Layouts. Missing components and JS runtime errors can leave individual blocks unusable.
4. Switch back with Layouts → default. If necessary, close the demo and write `default` into the shared home's active-layout.txt.

## MCP

Send the following tool names and arguments to the CLI MCP server that shares the demo home.

- `list_layouts {}`
- `install_layout {"name":"middle-earth","source":"https://github.com/joaovitorwoliveira/herdr-middle-earth"}`
- `install_layout {"name":"nightglass-phone","source":"https://github.com/PickleHik3/herdr-nightglass/tree/main/nightglass-phone"}`
- `use_layout {"name":"middle-earth"}`
- `use_layout {"name":"default"}`

Repo URLs use main. A tree URL can specify a branch and subfolder. Names and URL segments support ASCII letters, digits, underscores and hyphens. Downloads and ZIPs are limited to 32 MB. Import reads layouts/NAME.json, JS and SVGs under mods, PNG wallpapers under backgrounds, matching JSON palettes under themes and license text when available. It runs no installer scripts. The shared home stores a snapshot under layouts/NAME.json and rejects duplicate installs. Back up that file before replacing it. Changes to the installed snapshot reload live. Editing the original source folder does not update the snapshot.

## Author a layout

Start with [pulse.json](../examples/pulse/layouts/pulse.json). Nest row, column and stack containers with unique IDs, children, padding and gap. Give children size.px or size.weight and use hidden to omit nodes. A block with content.tab set to active hosts the existing workspace including splits. Only one workspace host is supported. Blocks are leaves and cannot include a children field. ZIP imports require one exact layouts/NAME.json path match. Use a GitHub tree URL to select a specific package in a repository with multiple matches. A failed switch clears the previous component state. Choose a valid package or default to recover. The tree allows 256 nodes and up to 12 script blocks.

Native blocks include spaces, agents, tabs, status, workspace, terminal, workspace-chrome, files, changes, fellowship, fellowship-status, terminals-bar and nightglass-phone. Native adapters take precedence over same-named scripts. The base AgentDeck theme supplies remaining appearance and artwork.

For a new content.mod called pulse, export a default class with render() or a function from [mods/pulse/main.js](../examples/pulse/mods/pulse/main.js). Relative imports stay within the module. The embedded QuickJS context provides these imports.

- gpui-kit exports View, div, image and svg. gpui-base exports h_flex and v_flex. See [the view builder](../crates/agentdeck-app/src/layout-kit.js) for chainable methods.
- herdr provides props(), panes(), spaces(), theme(), window() and run(). Click callbacks can request pane.focus or space.focus with an id, space.select, space.new or app.palette. Components can use init, periodic timers, layout(), settings().dark and component-local shared/setShared. Left press and release run together on click.
- Snapshots refresh about twice a second. Each runtime has an 8 MiB memory budget and a 15 ms render budget. Use trusted code only. The engine runs in the app process without a Node, shell, network or filesystem bridge.

## Compatibility boundary

The original Middle-earth realms component runs in QuickJS with its packaged SVGs. Its Git probes, drag reorder and remote-machine services are unavailable. Fellowship, status and the Nightglass Phone inbox still use native adapters. The Layouts menu lists unimplemented element methods reported by each running component. Relative positioning, nested scroll controls, size notifications and mouse motion remain unsupported. Flex sizing is approximate. Reimport older packages for embedded artwork. Unimplemented GPUI methods, provider services, arbitrary Herdr commands and external art pipelines require additional support. Check visuals and behavior before adopting a third-party layout. Installation alone only verifies package structure.

## Visual checks

Check at 800 × 540 and 1100 × 720 logical pixels with 150% display scaling. Inspect the top and bottom of toolbar controls, sidebar heading padding, active tab clearance above the scrollbar and the right edge of CPU and RAM readings.

Package terminal tabs and the JavaScript panes() snapshot follow configured space and pane order. Open sessions missing from configuration follow in target ID order. Only the inbox ranks sessions by attention and activity.
