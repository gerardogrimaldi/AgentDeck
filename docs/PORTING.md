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
4. Release assets and the updater.

## Limits

- No Mac here: macOS is only checked by GitHub's runners until someone runs it on a Mac.
- Code signing is skipped (paid): macOS will warn about an unidentified developer.

## Log

- Dec 28: plan written; CI jobs for ubuntu-latest and macos-latest added, not required yet
  (`continue-on-error`) so main stays green while they're fixed.
