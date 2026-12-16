# AGENTS.md — Kora (`main`)

Before making any code edits in this repository, read:
1. `docs/kora-v2-architecture.md`
2. `docs/rules.md`
3. `AGENT_SETUP.md`

## Commands
- Rust workspace tests: `cargo test --workspace`
- Rust lint gate: `cargo clippy --workspace --all-targets -- -D warnings`
- Desktop frontend check: `cd apps/kora-desktop && npm run typecheck && npm test && npm run build`
- Desktop Tauri bundle: `cd apps/kora-desktop && npx @tauri-apps/cli@2 build`

## Scope Rules
- All core Rust code lives under `crates/kora-core`, `crates/kora-mcp`, and `crates/kora-server` (`#![forbid(unsafe_code)]`).
- Desktop app lives under `apps/kora-desktop/`; cross-agent MCP skill lives under `skills/kora/SKILL.md`.
- Never commit `.sqlite`, `.dll`, `.exe`, `node_modules/`, `target/`, `.env`, or temporary task specs (`_cursor_*.md`).
