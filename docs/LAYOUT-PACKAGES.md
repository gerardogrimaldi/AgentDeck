# Layout packages

## Try one

1. Open the gear menu, then Theme: Layout picks the interface (default or an installed package) and Install layout… adds one. An active package also has a Layouts menu at the top.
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

A repo URL uses the repository's default branch. A tree URL can specify a branch and subfolder. Names and URL segments support ASCII letters, digits, underscores and hyphens. Downloads and ZIPs are limited to 32 MB. Import reads layouts/NAME.json, JS, PNGs and SVGs under mods, PNG wallpapers under backgrounds, matching JSON palettes under themes and license text when available. It runs no installer scripts. The shared home stores a snapshot under layouts/NAME.json and rejects duplicate installs. Back up that file before replacing it. Changes to the installed snapshot reload live. Editing the original source folder does not update the snapshot.

## Author a layout

Start with [pulse.json](../examples/pulse/layouts/pulse.json). Nest row, column and stack containers with unique IDs, children, padding and gap. Give children size.px or size.weight and use hidden to omit nodes. A block with content.tab set to active hosts the existing workspace including splits. Only one workspace host is supported. Blocks are leaves and cannot include a children field. ZIP imports require one exact layouts/NAME.json path match. Use a GitHub tree URL to select a specific package in a repository with multiple matches. A failed switch clears the previous component state. Choose a valid package or default to recover. The tree allows 256 nodes and up to 12 script blocks.

Native blocks include spaces, agents, tabs, status, workspace, terminal, workspace-chrome, files, changes, fellowship, fellowship-status, and terminals-bar. A bundled mods/NAME/main.js takes priority over the native block of that name, except for the workspace and terminal hosts. The installer uses the same selection rule as the renderer. The base AgentDeck theme supplies remaining appearance and artwork.

For a new content.mod called pulse, export a default class with render() or a function from [mods/pulse/main.js](../examples/pulse/mods/pulse/main.js). Relative imports stay within the module. The embedded QuickJS context provides these imports.

- gpui-kit exports View, div, image and svg. gpui-base exports h_flex and v_flex. See [the view builder](../crates/agentdeck-app/src/layout-kit.js) for chainable methods.
- herdr provides props(), panes(), spaces(), theme(), window() and run(). Click callbacks can request pane.focus or space.focus with an id, space.select, space.new or app.palette. Components can use init, periodic timers, layout(), settings().dark and package-local shared/setShared. Left press and release run together on click.
- Async code works: promise callbacks, `await` and `cx.spawn(async cx => …)` run before the next render. `cx.notify()` asks for a render within about 50 ms instead of the next refresh.
- `notify({title, body, level})` shows the text in the window's message line, prefixed with the layout name, at most one every 3 s. Warning and error levels show as errors. Actions and timeouts are ignored. `setBadge(text)` shows up to 12 characters on the Layouts menu, and `setBadge(null)` clears it. `knownAgents()` resolves to Claude Code, Codex and Claude Code on Ollama, with `run` and whether each is installed on this PC. Other machines are refused.
- `home()` and `appHome()` return null, `exec` and `watchFolder` are undefined, and `fs/promises` `readFile`/`writeFile` reject with "No file access". Packages that import them still load. `Popup.new(id, trigger).content(view)` draws the content as a layer over the trigger, clipped by its pane, unlike GPUI.
- A builder method the bridge lacks does nothing and is listed under Unsupported in the Layouts menu instead of stopping the view.
- Snapshots refresh about twice a second. Each runtime has an 8 MiB memory budget and a 15 ms render budget. Use trusted code only. The engine runs in the app process without a Node, shell, network or filesystem bridge.

## Package runtime

The same renderer serves all installed packages. JSON containers distribute available space by weight after fixed sizes and minima, then redistribute space when a child reaches its maximum. Terminal tabs support drag and drop within a space. Reordering changes the saved pane order. Browser tabs also appear in the tab strip.

The JS builder supports horizontal and vertical groups, measured text widths, absolute image layers, opacity loops, nested vertical scrolling, hover callbacks and same-module popup views and dialogs from other bundled modules. In a click callback, call openOverlay({mod: "status", props: {details: true}}) from a status module. Branch on props()?.details in render() and use closeOverlay() to dismiss it. A component can also handle drag between identified rows by supplying left mouse down, mouse move and left mouse up handlers. The bridge delivers those events together on drop. space.move uses a one-based index.

The original Middle-earth realms, fellowship and fellowship-status modules run from their installed JS. Pulse and the separate status override demo exercise the same loader. Open Layouts to see any reported unsupported view methods.

## Compatibility boundary

- agents() and terminals() expose the open session list including shells. Use program.agent to distinguish agent panes. The roster may group sessions differently from the stable tab order.
- The Machines button opens AgentDeck controls for existing SSH, WSL and Docker panes. Add a pane to the selected space and choose its execution environment in the editor. Start, stop, edit or focus a session using these controls. The machines() bridge exposes remote names for open panes. Opt-in [machine monitoring](MANUAL.md#machine-monitoring-in-layout-packages) supplies fresh samples through nightglass-phone.stats-all and machine metadata. AgentDeck runs fixed probes independently of package JS. Host provisioning and Herdr-specific background services remain unavailable.
- Nightglass Phone runs its own JavaScript. Its inbox, details header and composer can communicate through package-local shared values and show or hide JSON blocks. The terminal is AgentDeck's native session. The composer can request a preview for a single line of text. Read the target and text before choosing Send and press Enter. No arbitrary command API is exposed to scripts.
- For a separate dialog, bundle mods/info/main.js and call openOverlay({mod: "info", props: {label: "Details"}}) from a click. The new module can read props() and shared() and call closeOverlay(). One external dialog is displayed at a time. Local storage and pin state are per component. Live changes to layout visibility and size are reset on switching packages.
- AgentDeck supplies the app icon for herdr.png, herdr.svg and agentdeck.png requests. The source package stays unchanged. Reimport pre-PNG snapshots for the other artwork.
- The GPUI bridge supports a subset of styling, input, transitions and events. Native notifications, arbitrary CLI calls, provider polling and full GPUI behavior are outside this implementation. Some missing icons use text symbols.
- Installation verifies structure. Always check a new layout's visuals and behavior. Reimport packages installed before artwork support to include their assets.

## Visual checks

Check at 800 × 540 and 1100 × 720 logical pixels with 150% display scaling. Inspect the top and bottom of toolbar controls, sidebar heading padding, active tab clearance above the scrollbar and the right edge of CPU and RAM readings.

Package terminal tabs and the JavaScript panes() snapshot follow configured space and pane order. Open sessions missing from configuration follow in target ID order. The inbox ranks sessions by attention and activity. JS views can also apply their own sorting.
