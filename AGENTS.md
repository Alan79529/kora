# AGENTS.md — Kora v2 (`feat/kora-v2`)

Before making any code edits in this worktree, read:
1. `docs/kora-v2-architecture.md`
2. `docs/kora-v2-dev-plan.md`
3. `docs/rules.md`

## Commands
- Rust check & test: `cargo test -p kora-core` / `cargo clippy --workspace --all-targets -- -D warnings`
- Frontend check: `cd apps/kora-desktop && npm run typecheck && npm test`
- Desktop build: `cd apps/kora-desktop && npm run tauri build`

## Scope Rules
- Keep legacy v1 crates (`crates/pkb-*`, `plugins/dsh-pkb-*`) untouched unless explicitly requested; all v2 work lives under `crates/kora-*`, `apps/kora-desktop/`, and `skills/kora-pkb/`.
- Never leave temporary task specs (`_cursor_task_*.md`) in git.
