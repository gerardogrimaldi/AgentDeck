# AgentDeck — notes for coding agents

- Read `docs/PLAN.md` first; it is the source of truth for scope and milestones.
- Config format: `docs/CONFIG.md`. AI interface: `docs/AI-INTERFACE.md`. Theming: `docs/THEMING.md`.
  Startup/supervision: `docs/STARTUP.md`.
- This repo is **public**: never commit personal configs, session ids, real paths, keys or tokens.
  Personal config lives in `Documents\AgentDeck\` on the user's machine, outside the repo.
- Toolchain: Rust stable, `x86_64-pc-windows-gnu` (no Visual Studio needed).
- All config reads/writes go through `agentdeck-core` (validation + atomic save + backup).
- Keep the docs in sync with the code in the same commit.
