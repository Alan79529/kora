# Kora v2 Engineering Rules & Guardrails

1. **Zero External LLM API Keys in Desktop App**: `apps/kora-desktop` and `crates/kora-*` MUST NEVER require OpenAI/Anthropic/Gemini API keys. Reasoning/distillation happens via external agents over `kora-mcp`; local embeddings run 100% offline.
2. **Human-Centered, No `.git/.pkb/` Repo Silos**: Organize strictly by `$KORA_HOME` + Domain `space` tags. Never couple `kora-core` to DSH/Cordis or per-repository `.pkb/` directories.
3. **SQLite Concurrency Discipline**: Always open SQLite with `WAL`, `busy_timeout = 5000`, `foreign_keys = ON`. Keep write transactions short. Never hold a transaction open across filesystem or HTTP I/O.
4. **Inbox Isolation Guarantee**: Memories with `status = 'inbox'` or `status = 'superseded'` MUST NEVER leak into `compile_briefing()` or default `recall_memory()`. Only `status = 'active'` enters active agent context.
5. **No C-Drive Bloat on Windows**: Default `$KORA_HOME` to `D:\kora_data` when `D:\` exists (overridable via `KORA_HOME` env var); any optional ONNX embedding weights live under `$HF_HOME/models/embeddings/`.
6. **Zero Secrets / Runtime Data in Git**: Never commit `.sqlite`, `.sqlite-wal`, `originals/`, `notes/`, `node_modules/`, `target/`, or `.env`.
7. **CJK + English First-Class**: Every search tokenizer, entity extractor, and UI typography stack MUST treat mixed Chinese–English technical text (`Multi-UAV 辅助的 MEC 场景`, `dsh-pkb`, `sqlite-vec`, `GRPO 微调`) as a first-class citizen.
8. **Verification Before Commit**: Every Rust crate must pass `cargo test` and `cargo clippy --all-targets -- -D warnings`; every frontend slice must pass `tsc --noEmit` and `vitest` / `vite build`.
9. **macOS-Inspired UI Craft**: Clean frosted sidebar, generous breathing room, crisp 1px hairlines, subtle elevation, instant keyboard navigation (`Ctrl+K`), zero cluttered dashboards or garish gradients.
