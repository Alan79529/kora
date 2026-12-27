# AGENTS.md — Kora (`v4.0.0` on `main`)

Kora is a **Local-First Personal Context OS & Cross-Agent MCP Memory Hub** (Rust + SQLite WAL Schema v4 + C++ ONNX Runtime + Tauri 2 Apple-inspired desktop app, zero cloud LLM API keys in runtime). In v4, Kora evolves toward a **Local-SLM-Governed Personal Context Engine** (`L0` passive transcript capture + `Kora-Gate` local System-1 decision model + 4-view multi-relational memory + offline Dreaming consolidation).

## Required Reading Before Editing
1. [docs/rules.md](docs/rules.md) — **Highest-priority engineering, Colab/ML & delegation rules (Rules 1–18)**
2. [docs/plans/kora-v4.1-plan.md](docs/plans/kora-v4.1-plan.md) — **v4.1 active RFC** (10-client overseas + domestic multi-agent adaptation, 6-source L0 capture, continuously extensible 5-Tier `Kora-QA`)
3. [docs/benchmarks/kora-qa-standard.md](docs/benchmarks/kora-qa-standard.md) — Frozen 5-Tier `Kora-QA` automated evaluation standard (`L1`–`L5`) & `qa/registry.json` contract
4. [docs/plans/kora-v4-research-and-architecture.md](docs/plans/kora-v4-research-and-architecture.md) — v4 core RFC (`exp00–exp08` Colab lineage, `Kora-Gate` System-1 model, L0 ingest & Dreaming)
5. [docs/plans/kora-v3-architecture-and-design.md](docs/plans/kora-v3-architecture-and-design.md) — v3 Apple HIG desktop UI, 5-tool MCP & WhisperFlow shared ASR baseline
6. [AGENT_SETUP.md](AGENT_SETUP.md) — Agent-first onboarding contract (10 clients: Cursor, Claude Code, Codex, WorkBuddy, OpenCode, Antigravity, Claude Desktop, Windsurf, Qoder, Trae)

## Repository Map
- `crates/kora-core/` — Storage, SQLite WAL (**Schema v4**: `raw_events`, `ingest_cursors`, `memory_relations`, `trust_tier`), 6-source L0 read-only passive transcript collectors (`ingest.rs`: Antigravity, Cursor, WhisperFlow, Codex, Claude Code, WorkBuddy + deterministic secret redactor), prefix-stable `compile_briefing()`, hierarchical heading chunking, FTS5 + C++ ONNX Runtime (`ort`) hybrid RRF + unified single-embed `find`, backlinks, offline wikilink suggestions, dual-channel glossary, evolving memory (`#![forbid(unsafe_code)]`)
- `crates/kora-mcp/` — Standalone stdio MCP server (`6` v4 tools: `kora_context`, `kora_find`, `kora_read`, `kora_write`, `kora_remember`, `kora_dream`; strict JSON Schema + multi-version protocol negotiation; `--version`, `--self-check`)
- `crates/kora-server/` — Local Axum HTTP API, URL web clipper, and shared-instance `:18000` `whisper-cs-asr` v6 proxy (switch, speakers, dual-channel hotwords, feedback)
- `apps/kora-desktop/` — Tauri 2 + React 19 + Tailwind v4 Apple HIG desktop app (seamless titlebar, 4+2 navigation, unified Memory + inline pending review, one-click 10-client MCP + Skill installer/syncer, shared WhisperFlow voice integration)
- `qa/` — Continuously extensible 5-Tier `Kora-QA` automated evaluation harness (`registry.json`, `run_qa.py` with `--compare` regression diff, `suites/l1..l4`, Playwright 4-quadrant E2E + DOM geometry/copy invariants under `qa/e2e/`)
- `ml/` — Isolated Python `uv` package (`kora-gate`) for offline `Kora-Eval`, frozen benchmarks (`ml/benchmarks/`), Colab Pro training (`exp01–exp08`), probability calibration (`ECE` / Temperature Scaling), and ONNX export (never required by desktop runtime)
- `docs/benchmarks/` — Frozen JSON/Markdown benchmark ledgers (`exp00` → `exp08`), `kora-qa-standard.md`, and archived `qa-runs/` reports
- `skills/kora/SKILL.md` — Cross-agent MCP behavior skill; `skills/kora-qa/SKILL.md` — Reusable Agent Skill for autonomous L1–L5 product evaluation & Apple HIG visual audit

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

# Kora-QA 5-Tier automated harness (L1-L4; follow with skills/kora-qa/SKILL.md for L5 visual audit)
$env:HTTP_PROXY=""; $env:HTTPS_PROXY=""; $env:ALL_PROXY=""
python qa/run_qa.py --tiers L1,L2,L3,L4 --compare docs/benchmarks/qa-runs/v4.1.0-rc2.json
```
