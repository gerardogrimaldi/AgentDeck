# Building

## Windows (no Visual Studio needed)

1. Rust with the GNU toolchain (per user, no admin):
   download `rustup-init.exe` for `x86_64-pc-windows-gnu` from https://rustup.rs, then
   ```
   rustup-init -y --default-host x86_64-pc-windows-gnu --profile minimal
   rustup component add clippy rustfmt
   ```
2. A full MinGW-w64 (the GNU toolchain needs `dlltool` **and** `as`; the copies bundled with
   Rust are not enough for crates that use `raw-dylib`, like `windows-sys`):
   ```
   winget install --id BrechtSanders.WinLibs.POSIX.UCRT -e --scope user
   ```
   and make sure its `mingw64\bin` folder is on your PATH.
3. Build, test, install:
   ```
   cargo build
   cargo test
   cargo clippy --all-targets
   cargo install --path crates/agentdeck-cli     # agentdeck.exe (CLI) in ~/.cargo/bin
   cargo install --path crates/agentdeck-app     # agentdeck-app.exe (window), same folder
   ```

The MSVC toolchain (`x86_64-pc-windows-msvc`) works too if you have the Visual Studio
C++ build tools; CI uses it.

## Trying it without touching your real config

Point `AGENTDECK_HOME` at a scratch folder:

```
set AGENTDECK_HOME=%TEMP%\agentdeck-try
agentdeck init
agentdeck space add demo --folder %TEMP%
agentdeck pane add demo hello --command "cmd /c echo hello & pause"
agentdeck start demo
```

## Layout

```
crates/agentdeck-core   model, validation, storage, launch, supervisor, import, secrets
crates/agentdeck-cli    the `agentdeck` binary (CLI + the exec-pane supervisor)
crates/agentdeck-app    the window (egui): `agentdeck-app`
crates/agentdeck-icongen renders assets/agentdeck.svg into the PNGs and .ico
crates/agentdeck-setup   the installer (embeds both .exe; see below)
assets/                 the icon (SVG source, PNGs, .ico embedded in both .exe files)
docs/                   design and reference
```

## The icon

`assets/agentdeck.svg` is the source. After changing it, regenerate the PNGs and the `.ico`:

```
cargo run -p agentdeck-icongen
```

`build.rs` in the app and the CLI embeds `assets/agentdeck.ico` into the `.exe` (via `windres`
on the GNU toolchain, `rc.exe` on MSVC); the window uses `assets/icon-256.png`.

## Releasing

The same tag also builds the Linux download (`packaging/linux/package.sh`, on Ubuntu 22.04),
tries it on a clean Ubuntu (`smoke.sh`) and adds it to the release.

Add the notes as `docs/releases/vX.Y.Z.md`, bump `version` in the root `Cargo.toml`, commit, then:

```
git tag vX.Y.Z
git push origin vX.Y.Z
```

`.github/workflows/release.yml` builds on Windows and publishes the GitHub Release with
`AgentDeck-vX.Y.Z-windows-x64.zip` (both `.exe`, README, LICENSE, INSTALL.md) and its SHA-256.

## How updates work

`agentdeck-core/src/update.rs`: the latest release of `gerardogrimaldi/AgentDeck` from the GitHub
API → if newer than `CARGO_PKG_VERSION`, download `AgentDeck-vX.Y.Z-windows-x64.zip`, verify it
against `…zip.sha256` (no checksum, no install), extract both `.exe`, then swap them in next to the
running program: running `.exe` files can't be overwritten on Windows but can be renamed, so the
current ones become `*.exe.old-<version>-<time>` and the new ones are copied in (rolled back on
any error). The window restarts into the new version; old copies are deleted on the next start.
So **always bump `version` in the root `Cargo.toml`** before tagging, or nobody gets the update.

## The installer

`crates/agentdeck-setup` is `AgentDeck-Setup.exe`. It embeds `agentdeck.exe` and
`agentdeck-app.exe` at build time from `AGENTDECK_PAYLOAD_DIR` (relative paths are taken from the
repo root); without it the setup builds with no payload and refuses to install:

```
cargo build --release -p agentdeck -p agentdeck-app
AGENTDECK_PAYLOAD_DIR=target/release cargo build --release -p agentdeck-setup
```

It installs per user (default `%LOCALAPPDATA%\Programs\AgentDeck`) with the same rename-swap as
the updater, writes shortcuts / user PATH / the uninstall entry under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentDeck`, and keeps a copy of itself
there as the uninstaller (`--uninstall`). `--silent` runs either without a window.

`.cargo/config.toml` links the C runtime statically on MSVC, so nothing else needs installing.

## Code signing (SignPath, free for open source)

`release.yml` signs with SignPath as soon as the repo has the secret `SIGNPATH_API_TOKEN` and the
variable `SIGNPATH_ORGANIZATION_ID` (optional: `SIGNPATH_PROJECT_SLUG`, default `agentdeck`;
`SIGNPATH_POLICY_SLUG`, default `release-signing`). Without them it publishes unsigned, as before.

Order: sign `agentdeck.exe` + `agentdeck-app.exe` (artifact configuration **binaries**) → build
the installer with the signed programs inside → sign the installer (artifact configuration
**setup**). Each is a signing request a maintainer approves on SignPath.

To get there:
1. Apply at <https://signpath.org/apply> (OSS conditions: OSI license, actively maintained,
   released already, MFA on GitHub and SignPath, the *Code signing policy* section in the README).
2. In SignPath: add the trusted build system **GitHub.com**, create the project `agentdeck`, the
   signing policy `release-signing`, and the two artifact configurations (product name `AgentDeck`,
   product version = the release version).
3. In GitHub: add the secret and variables above.

## Browser tabs and WebView2Loader.dll

Browser tabs use WebView2 through `wry`. MSVC builds (the releases, CI) link the loader in statically and need nothing more. With the GNU toolchain its bindings import `WebView2Loader.dll`, which would
stop the program from starting without the DLL beside it. `crates/agentdeck-app/build.rs` builds
the loader (from the `webview2-com-sys` crate in the Cargo registry) into the app, and
`src/webview2_loader.rs` stands in for its five functions: the DLL is loaded when the first
browser tab opens, from beside the program or else from that built-in copy (written to
`%LOCALAPPDATA%\AgentDeck`). Check with `objdump -p agentdeck-app.exe | grep -i webview2`:
nothing should show.

## Leaving features out

`release-features.toml` lists what a release includes; the release workflow builds with
`--no-default-features --features <the ones set to true>`. Locally the same: e.g.
`cargo build -p agentdeck-app --no-default-features` builds the window without browser tabs (no
wry/WebView2; browser panes then say the build has none).

