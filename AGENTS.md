# AGENTS.md — Kora (`v3` stable on `main` · `v4` R&D on `feat/kora-v4-architecture`)

Kora is a **Local-First Personal Context OS & Cross-Agent MCP Memory Hub** (Rust + SQLite WAL Schema v4 + C++ ONNX Runtime + Tauri 2 Apple-inspired desktop app, zero cloud LLM API keys in runtime). In v4, Kora evolves toward a **Local-SLM-Governed Personal Context Engine** (`L0` passive transcript capture + `Kora-Gate` local System-1 decision model + 4-view multi-relational memory + offline Dreaming consolidation).

## Required Reading Before Editing
1. [docs/rules.md](docs/rules.md) — **Highest-priority engineering, Colab/ML & delegation rules (Rules 1–18)**
2. [docs/plans/kora-v4-research-and-architecture.md](docs/plans/kora-v4-research-and-architecture.md) — **v4 active RFC** (2026 frontier teardown, `exp00–exp08` Colab lineage, `Kora-Gate` System-1 model, L0 ingest & Dreaming)
3. [docs/plans/kora-v3-architecture-and-design.md](docs/plans/kora-v3-architecture-and-design.md) — v3 Apple HIG desktop UI, 5-tool MCP & WhisperFlow shared ASR baseline
4. [docs/benchmarks/exp00-baselines.md](docs/benchmarks/exp00-baselines.md) — Frozen M0 baseline audit & [exp00-v3-bad-cases.md](docs/benchmarks/exp00-v3-bad-cases.md)
5. [AGENT_SETUP.md](AGENT_SETUP.md) — Agent-first onboarding contract & `kora-mcp` CLI expectations

## Repository Map
- `crates/kora-core/` — Storage, SQLite WAL (**Schema v4**: `raw_events`, `ingest_cursors`, `memory_relations`, `trust_tier`), L0 read-only passive transcript collectors (`ingest.rs`: Antigravity, Cursor, WhisperFlow + deterministic secret redactor), prefix-stable `compile_briefing()`, hierarchical heading chunking, FTS5 + C++ ONNX Runtime (`ort`) hybrid RRF + unified single-embed `find`, backlinks, offline wikilink suggestions, dual-channel glossary, evolving memory (`#![forbid(unsafe_code)]`)
- `crates/kora-mcp/` — Standalone stdio MCP server (`5` v3 tools: `kora_context`, `kora_find`, `kora_read`, `kora_write`, `kora_remember`; `--version`, `--self-check`)
- `crates/kora-server/` — Local Axum HTTP API, URL web clipper, and shared-instance `:18000` `whisper-cs-asr` v6 proxy (switch, speakers, dual-channel hotwords, feedback)
- `apps/kora-desktop/` — Tauri 2 + React 19 + Tailwind v4 Apple HIG desktop app (seamless titlebar, 4+2 navigation, unified Memory + inline pending review, one-click multi-agent MCP + Skill installer, shared WhisperFlow voice integration)
- `ml/` — Isolated Python `uv` package (`kora-gate`) for offline `Kora-Eval`, frozen benchmarks (`ml/benchmarks/`), Colab Pro training (`exp01–exp08`), probability calibration (`ECE` / Temperature Scaling), and ONNX export (never required by desktop runtime)
- `docs/benchmarks/` — Frozen JSON/Markdown benchmark ledgers (`exp00` → `exp08`) and bad-case autopsies
- `skills/kora/SKILL.md` — Cross-agent MCP v3 behavior skill

## Core Non-Negotiable Guardrails (Summary of `docs/rules.md` Rules 1–18)
- **Zero Cloud LLM Keys in Runtime (Rule 1 & 18)**: Desktop & Rust crates must never require external LLM API keys or a Python runtime; `Kora-Gate` deploys as local INT8/FP16 ONNX inside `kora-core`'s existing C++ `ort` engine with graceful fallback to v3 RRF.
- **No Global Lock Starvation (Rule 10 & 15)**: Never hold `KoraEngine`'s `Mutex<Connection>` across neural embedding/gate inference, L0 transcript scanning, folder scanning, or HTTP I/O. All L0 source reads are read-only and run `redact_secrets()` before touching SQLite.
- **Instant Window Boot (Rule 11)**: Tauri window must open in `< 200 ms`; bind loopback first and initialize engine asynchronously.
- **Inbox Zero-Leakage & Prefix Stability (Rule 4 & 15)**: `inbox` and `superseded` memories never leak into `compile_briefing()` or default `recall_memory()`; pinned profile order stays deterministic by `(kind_rank, id)` to preserve upstream LLM KV Prefix-Cache hits.
- **Colab 23:30 Power-Off & Zero-Leakage Eval (Rule 16)**: Local host cuts power at **23:30** daily — never launch long Colab Tunnel jobs within ~50 min of 23:30. Always run local `pytest`/`ruff` before Colab, guard T4 FP16 vs L4 BF16 via `precision.py`, cache weights under `D:\hf_cache`, and pass all synthetic training data through `FrozenLeakFilter` (`Jaccard < 0.45`, `edit sim < 0.55`).
- **Role Boundaries & Cursor CLI Employee (Rule 17)**: You are the Lead Architect, Designer & Commander (owning architecture, RFCs, frontend aesthetics, ML experimental design, and real-machine verification); **Cursor CLI is your coding employee** — delegate focused ≤ 5–8 file coding slices to `agent -p --model grok-4.7-xhigh-fast` via temporary `_cursor_task_*.md` (deleted before commit).
- **Cross-Agent Copy Neutrality (Rule 13)** & **Real-Dataset Release Gate (Rule 14)**: Keep generic UI copy vendor-neutral and verify compiled release binaries against ~1 MB real datasets (`p99 < 100 ms`) before shipping installers.

## Verification Commands
```powershell
# Rust core, MCP & server
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Tauri desktop backend & frontend
cd apps/kora-desktop/src-tauri && cargo test && cargo clippy --all-targets -- -D warnings
cd apps/kora-desktop && npm run typecheck && npm test && npm run build

# ML evaluation & Kora-Gate Python suite
cd ml && uv run ruff check src tests && uv run pytest -q
```
