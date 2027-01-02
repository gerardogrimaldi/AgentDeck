# Linux and macOS: handoff

Branch `port/unix`. The plan is item 17 in [NEXT.md](NEXT.md). Update this file at each
checkpoint with what was verified and how; never claim a platform works from a compile alone.

## Where it starts (v0.1.69)

Portable already:
- Consoles: `portable-pty` (ConPTY on Windows, a Unix pty elsewhere).
- The window: eframe/egui with glow.
- The host process (consoles that outlive the window) talks over `127.0.0.1` TCP, not a
  named pipe: nothing to replace there.
- Several modules already have a non-Windows branch: `update.rs`, `secrets.rs`, `notify.rs`,
  `single.rs`, `chrome.rs`, `attach.rs`.

## Checking Linux from Windows

Rust's Linux target plus zig as the C compiler and linker (rquickjs and aws-lc-sys compile C):

    rustup target add x86_64-unknown-linux-gnu
    winget install zig.zig

The C builder passes `--target=x86_64-unknown-linux-gnu`, which zig refuses: wrap it in a script
that drops that flag and calls `zig cc -target x86_64-linux-gnu` (`zig c++` for C++, `zig ar`), then
point `CC_x86_64_unknown_linux_gnu`, `CXX_…`, `AR_…` and `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER`
at those scripts. Use its own `CARGO_TARGET_DIR`. Then:

    cargo clippy --target x86_64-unknown-linux-gnu --workspace --exclude agentdeck-setup --all-targets --no-default-features -- -D warnings
    cargo build  --target x86_64-unknown-linux-gnu -p agentdeck -p agentdeck-app --no-default-features

This compiles and links; it doesn't run anything. macOS can't be checked this way (no SDK).

To run the tests on Linux, build them with `cargo test … --no-run --message-format=json`, take
the test executables from the JSON, and run them in Docker (`ubuntu:24.04`, with `git` installed
and a git name and email set) with the target folder mounted. Tests that find repo files through
`env!("CARGO_MANIFEST_DIR")` fail there (that path is the Windows one); on real Linux they don't.

Windows-only, to fence off or replace:
- `notify.rs` (tray, toasts, global hotkey; about 800 lines of Win32).
- `chrome.rs` (window corners, dragging, effects), `single.rs` (one window per home).
- `webview2_loader.rs` and the `browser` feature (wry with WebView2). Linux needs WebKitGTK,
  macOS WKWebView; until then the feature is off there.
- PowerShell: the default shell (`model.rs`, `launch.rs`), and scripts in `firewall.rs`,
  `accounts.rs`, `logins.rs`, `import.rs`, `update.rs`, `settings.rs`.
- `explorer`, `cmd /c start`: opening files, folders and scripts (`terminal.rs`, `dialogs.rs`,
  `editors.rs`, `main.rs`).
- `std::os::windows::process::CommandExt` (hiding console windows): `task.rs`, `console.rs`.
- Installer and packaging: `agentdeck-setup`, MSIX, winget.

## Steps

1. Compile and test on Linux and macOS (CI jobs, browser off). Windows-only code goes behind
   `cfg(windows)` with the simplest honest fallback (a feature that says it isn't available
   there rather than pretending).
2. Make it usable: login shell as default shell, `xdg-open`/`open`, config folders per system,
   the Firewall and Tailscale helpers hidden off Windows.
3. Tray, notifications, browser tabs per system.
4. Release assets and the updater. Done on Linux (v0.1.92); not on macOS.

The window can be opened with no screen through Xvfb and software OpenGL (in the container:
`xvfb imagemagick libgl1 libegl1 libgl1-mesa-dri libxkbcommon-x11-0 libxcursor1 libxrandr2
libxi6 libgtk-3-0 fonts-dejavu-core`), then `DISPLAY=:99 LIBGL_ALWAYS_SOFTWARE=1 agentdeck-app`
and `import -window root shot.png`. Nothing can be clicked this way; it shows that it draws.

A clickable Linux desktop for trying it by hand: an Ubuntu image with XFCE (panel with a tray,
xfce4-notifyd), Thunar, NetSurf, zenity, Xvfb, x11vnc and noVNC, started with the Linux build
mounted, on 127.0.0.1:6080 (open /vnc.html). Stop the container before replacing the programs it
runs: a copy over a running program came out damaged once and crashed (not an AgentDeck bug).

## Limits

- No Mac here: macOS is only checked by GitHub's runners until someone runs it on a Mac.
- Code signing is skipped (paid): macOS will warn about an unidentified developer.

## Log

- Dec 28: plan written; CI jobs for ubuntu-latest and macos-latest added, not required yet
  (`continue-on-error`) so main stays green while they're fixed.
- Dec 28, step 1 for Linux: clippy with warnings denied passes for x86_64-unknown-linux-gnu, and
  both programs build and link (agentdeck 79 MB, agentdeck-app 189 MB, debug). Not run yet.
  Changes: `console attach` has a Unix terminal (raw mode and size through libc); one window
  per config folder on Unix with a lock on state/window.lock (std file locks); the Windows-only
  tray types are marked as such; a Windows-only helper in secrets.rs fenced off. Windows: fmt,
  both clippy runs and all tests still pass. macOS: only CI will tell.
- Dec 28, Linux tests in Docker (ubuntu:24.04): 284 of 288 pass; the 4 left read repo files
  through the compile-time Windows path (`tells_agents_about_their_space`, `package_lifecycle`,
  `local_gallery`, `failed_load_clears_old_view_and_recovers`), to confirm on CI. Bugs found and
  fixed:
  - `launch::which` (finding any program) only accepted Windows extensions: on Linux and macOS
    nothing would have started. Now the file itself, if it has an execute bit. Same in
    `editors::on_path`.
  - QuickJS built without optimizations (debug builds) went past its 256 KB stack on every
    script with clang (Linux, macOS): `rquickjs-sys` is now built at opt-level 2 in debug too.
  - File addresses (`cdp::file_url`) and Ctrl+click on full paths with spaces only knew `C:\`
    and `\\server` paths; `/` paths now work off Windows.
  - `is_plain_shell` reads the program name whichever separators the path uses (a Windows
    config read on Linux), and tests that ran `cmd` use `sh` off Windows.
- Dec 28, step 2 on Linux (Docker):
  - The config folder is ~/.config/agentdeck (macOS: ~/Library/Application Support/AgentDeck);
    Windows keeps Documents\AgentDeck.
  - Consoles without a command run the login shell (`$SHELL -l`, `login` in Settings, the
    default off Windows); a config saying powershell or cmd gets it too. Settings lists the
    system's shells.
  - Verified: `agentdeck init`, `space add`, `pane add`, `console start` (the host starts from
    `agentdeck-app`, found by its Linux name), `console send`, `console read` (bash in the pane's
    folder answered).
  - The window opens on Xvfb: spaces, cards, tabs, status bar, and the console started from the
    CLI shown running in its tab.
  - Fixed: the program names were `agentdeck.exe` / `agentdeck-app.exe` in several places
    (`util::CLI_EXE` / `APP_EXE` now); files and folders open with `xdg-open` / `open` and show
    in their folder with Finder (`util::open_path`, `util::reveal`); scripts run in Terminal on
    macOS or x-terminal-emulator on Linux, and .sh files count as scripts there; the symbol and
    bold fonts come from each system's usual places; `console read --lines N` gave the screen's
    blank bottom rows (any system): now the last N lines with something on them; CLI help texts.
  - Still off Windows: the tray and notifications, the global hotkey, browser tabs, logging in
    to accounts from Settings (opens PowerShell), the firewall check (says nothing), the
    installer and the updater. The card's folder icon is an emoji DejaVu lacks.
- Dec 28, step 3 on Linux:
  - Tray: a StatusNotifierItem (`tray_linux.rs`, the `ksni` crate over the zbus the app
    already had) with the Windows tray's menu: Open, each space with Open and Start or Stop,
    Pause notifications, Settings…, Quit; a left click brings the window up. With no tray on the
    desktop (no StatusNotifierWatcher, e.g. GNOME without the AppIndicator extension) there's
    none, and "close to tray" closes normally instead of hiding the window where nothing brings
    it back; the same if the panel goes away later. Not seen yet: Docker has no tray panel.
  - Notifications: `notify-send` with an Open action; a click brings the window up on that
    console. Checked: notify-send runs (exit 0) against dunst in Docker. macOS: osascript
    (no click-through).
  - Browser tabs: no engine off Windows yet (WebKitGTK alongside winit is its own job): the tab
    says so and has Open in your browser. Seen on Xvfb.
  - Agents' headless browser: Edge, Chrome or Chromium wherever each system keeps them (PATH on
    Linux, /Applications on macOS), and cleaned up by those process names. Not run yet.
  - The default theme's Windows fonts (Segoe UI, Consolas…) fall back to the built-in ones
    quietly off Windows instead of an error at every start.
  - Fixed on every system: the browser tab said "Loadingâ€¦" (a double-encoded "…" since
    Dec 23).
  - Not done: the global hotkey (X11 only on Linux; Wayland has none), browser tabs inside the
    window.
- Dec 28, looking for features that did nothing off Windows (the folder picker was one):
  - Fixed: Launch at login (an XDG autostart entry on Linux, a LaunchAgent on macOS; it was a
    no-op), secrets (`secret:` from the Linux keyring through secret-tool, the macOS Keychain
    through security; it failed), fonts named in a theme (searched only Windows' font folders;
    now Linux's and macOS's, and their subfolders), editors in macOS /Applications, panes set to
    open in Windows Terminal (inside AgentDeck elsewhere instead of failing to start wt), the
    updater (offered the Windows download on any system; nothing off Windows until step 4).
  - Hidden off Windows: the global hotkey (Settings and the shortcuts card), Runs on WSL.
  - Words: messages that said Windows where any system is meant.
  - Checked on Linux: a secret stored with secret-tool reached the pane; Launch at login wrote
    ~/.config/autostart/agentdeck.desktop; the window runs.
- Dec 29: browser tabs and the global hotkey on Linux (main v0.1.71 merged first).
  - Browser tabs: WebKitGTK pages as X11 children of the window (`linux_web.rs`), GTK on a thread
    of its own (turning it from the window's loop meant 60 redraws a second: 326% of a core in
    software rendering; now 2%). Under Wayland the app runs through XWayland.
  - Found by testing: winit catches the X errors of every connection, and GTK's harmless
    GLXBadWindow made the next window (the space switcher) fail and crash the app. Errors from
    other connections are ignored (`linux_web::keep_errors_apart`).
  - Hotkey: a key grab on the X root window (`x11_hotkey.rs`); hidden on Wayland, which lets no
    program take keys from the others.
  - Checked in Docker (Xvfb, xfwm4): a page loads, takes typing, the address bar navigates, a
    menu hides it, another tab parks it, closing the tab removes it; the hotkey opens the
    switcher with and without a page, window shown or minimized.
  - Not on Linux: a browser tab in a window of its own, agents driving the window's tabs (no
    DevTools in WebKit; they use a headless browser).
  - Needs `libwebkit2gtk-4.1` at run time and its -dev package to build (an image with Rust and
    it, built on Ubuntu 24.04, compiles on this PC; zig can't, it has no WebKitGTK).

