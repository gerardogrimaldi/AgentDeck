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
docs/                   design and reference
```
