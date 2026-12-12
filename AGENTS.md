# AGENTS.md (`dsh-pkb`)

This repository implements `dsh-pkb`: a local-first, host-agnostic Personal Knowledge Base (Tantivy BM25 + local Vector Hybrid Search) and Evolving Memory Engine (Rust `pkb-engine` / `pkb-rpc` / `pkb-sidecar`) with thin adapters for DSH, standard MCP (`Cursor` / `Antigravity` / `Claude Code`), and a standalone local Web Workbench, loosely coupled to `whisper-cs-asr` over OpenAI-compatible HTTP.

Before editing code, read:
1. [docs/v2-pkb-memory-mcp-architecture.md](docs/v2-pkb-memory-mcp-architecture.md) — **Master v2 Architecture, Schemas, MCP Contract, Hybrid Search, Memory Lifecycle, Knowledge Graph & Eval Spec**.

## Hard Constraints
- **Rust core (`crates/pkb-engine`) is the single source of truth**; keep zero Docker/GPU hard dependencies in `dsh-pkb`.
- **Backwards compatibility**: Never break existing v1 JSON-RPC methods (`status`, `ingest`, `list_documents`, `search`, `read`, `remember`, `list_memory`, `memory_digest`, `set_pin`, `domain_glossary`, `promote_to_memory`).
- **ASR stays optional**: `asr.enabled` defaults to `false`; zero network calls to ASR when disabled.
- **Verification before commit**:
  - `cargo test --workspace` must pass with 0 failures and 0 new warnings.
  - `plugins/dsh-pkb-host`: `npm run typecheck && npm test` must pass.
  - `plugins/dsh-pkb-client`: `npm test` must pass.
  - Any new packages (`plugins/dsh-pkb-mcp`, `apps/pkb-workbench`) must have clean automated tests.
- **No binaries/weights/audio in Git**: Cache any local ONNX embedding models strictly under `HF_HOME` (`D:\hf_cache`).
