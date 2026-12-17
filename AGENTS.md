# AGENTS.md — Kora (`main`)

Kora is a **Local-First Personal Context OS & Cross-Agent MCP Memory Hub** (Rust + SQLite WAL + C++ ONNX Runtime + Tauri 2 desktop app, zero cloud LLM API keys).

## Required Reading Before Editing
1. [docs/rules.md](docs/rules.md) — **Highest-priority engineering rules & release gates (Rules 1–14)**
2. [docs/kora-v2-architecture.md](docs/kora-v2-architecture.md) — Core architecture (L1 Vault, L2 Evolving Memory Inbox, L3 Knowledge Graph, MCP & Voice bridge)
3. [AGENT_SETUP.md](AGENT_SETUP.md) — Agent-first onboarding contract & `kora-mcp` CLI expectations

## Repository Map
- `crates/kora-core/` — Storage, SQLite WAL, FTS5 + C++ ONNX Runtime (`ort`) hybrid RRF search, denoised entity graph, evolving memory (`#![forbid(unsafe_code)]`)
- `crates/kora-mcp/` — Standalone stdio MCP server (`9` tools, `--version`, `--self-check`)
- `crates/kora-server/` — Local Axum HTTP API, URL web clipper, and decoupled `whisper-cs-asr` proxy
- `apps/kora-desktop/` — Tauri 2 + React 19 + Tailwind v4 macOS-style desktop app (native folder picker, one-click multi-agent connector, Ollama-style voice engine manager)
- `skills/kora/SKILL.md` — Cross-agent MCP behavior skill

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
