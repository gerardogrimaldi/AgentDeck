# AgentDeck — notes for coding agents

- Read `docs/PLAN.md` first; it is the source of truth for scope and milestones.
- Config format: `docs/CONFIG.md`. AI interface: `docs/AI-INTERFACE.md`. Theming: `docs/THEMING.md`.
  Startup/supervision: `docs/STARTUP.md`.
- This repo is **public**: never commit personal configs, session ids, real paths, keys or tokens.
  Personal config lives in `Documents\AgentDeck\` on the user's machine, outside the repo.
- Toolchain: Rust stable, `x86_64-pc-windows-gnu` (no Visual Studio needed).
- All config reads/writes go through `agentdeck-core` (validation + atomic save + backup).
- Build/test: see `docs/BUILDING.md`. Before committing: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- `crates/agentdeck-core/src/home_agents.md` is the AGENTS.md written into the user's config folder; keep it in sync with the CLI.
- Keep the docs in sync with the code in the same commit.
