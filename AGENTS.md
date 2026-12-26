# AGENTS.md — Kora (`v3`)

Kora is a **Local-First Personal Context OS & Cross-Agent MCP Memory Hub** (Rust + SQLite WAL Schema v3 + C++ ONNX Runtime + Tauri 2 Apple-inspired desktop app, zero cloud LLM API keys).

## Required Reading Before Editing
1. [docs/rules.md](docs/rules.md) — **Highest-priority engineering rules & release gates (Rules 1–14)**
2. [docs/plans/kora-v3-architecture-and-design.md](docs/plans/kora-v3-architecture-and-design.md) — v3 product, Apple HIG UI, 5-tool MCP & WhisperFlow shared ASR blueprint
3. [AGENT_SETUP.md](AGENT_SETUP.md) — Agent-first onboarding contract & `kora-mcp` CLI expectations

## Repository Map
- `crates/kora-core/` — Storage, SQLite WAL (Schema v3), hierarchical heading chunking, FTS5 + C++ ONNX Runtime (`ort`) hybrid RRF + unified single-embed `find`, backlinks, offline wikilink suggestions, context-aware dual-channel glossary (`hotwords` + `prompt`), evolving memory (`#![forbid(unsafe_code)]`)
- `crates/kora-mcp/` — Standalone stdio MCP server (`5` v3 tools: `kora_context`, `kora_find`, `kora_read`, `kora_write`, `kora_remember`; `--version`, `--self-check`)
- `crates/kora-server/` — Local Axum HTTP API, URL web clipper, and shared-instance `:18000` `whisper-cs-asr` v6 proxy (switch, speakers, dual-channel hotwords, feedback)
- `apps/kora-desktop/` — Tauri 2 + React 19 + Tailwind v4 Apple HIG desktop app (seamless titlebar, 4+2 navigation, unified Memory + inline pending review, one-click multi-agent MCP + Skill installer, shared WhisperFlow voice integration)
- `skills/kora/SKILL.md` — Cross-agent MCP v3 behavior skill

## Core Non-Negotiable Guardrails (Summary of `docs/rules.md`)
- **Zero Cloud LLM Keys**: Desktop & Rust crates must never require external LLM API keys; all indexing/embeddings run offline.
- **No Global Lock Starvation (Rule 10)**: Never hold `KoraEngine`'s `Mutex<Connection>` across neural embedding inference, folder scanning, or HTTP I/O. Bulk `import_folder` must commit FTS5 + graph in `< 2 s` and defer 512-d ONNX embeddings to the background worker.
- **Instant Window Boot (Rule 11)**: Tauri window must open in `< 200 ms`; bind loopback first and initialize engine asynchronously.
- **Inbox Zero-Leakage (Rule 4)**: `inbox` and `superseded` memories must never leak into `compile_briefing()` or default `recall_memory()`.
- **Cross-Agent Copy Neutrality (Rule 13)**: Never hardcode a single vendor (e.g. "Cursor") in generic UI copy or onboarding titles; Kora serves all MCP agents.
- **Real-Dataset Release Gate (Rule 14)**: Before shipping any installer touching DB, embedder, startup, or import, run the real release binary against a ~1 MB (1,500+ chunk) folder while concurrently polling `/health` (`p99 < 100 ms`, `0` timeouts).

## Verification Commands
```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/kora-desktop/src-tauri && cargo test && cargo clippy --all-targets -- -D warnings
cd apps/kora-desktop && npm run typecheck && npm test && npm run build
```
