# AGENTS.md — Kora (`v4.1.0`)

Local-First Personal Context OS & Cross-Agent MCP Memory Hub (`#![forbid(unsafe_code)]` Rust + SQLite WAL v4 + C++ ONNX Runtime + Tauri 2 / React 19).

## Repo Map
- `crates/kora-core/` — Storage, WAL v4, 6-source read-only L0 collectors (`ingest.rs`), prefix-stable `compile_briefing()`, FTS5 + `ort` ONNX RRF, `Kora-Gate` local inference, graph/glossary.
- `crates/kora-mcp/` — Stdio MCP server (`6` tools, multi-version protocol negotiation, strict JSON Schema).
- `crates/kora-server/` — Local Axum HTTP API, web clipper, shared `:18000` WhisperFlow ASR proxy.
- `apps/kora-desktop/` — Tauri 2 + React 19 Apple HIG app (10-client MCP + Skill installer/syncer).
- `qa/` — Extensible 5-Tier `Kora-QA` harness (`registry.json`, `run_qa.py`, Playwright `qa/e2e/`).
- `ml/` — Offline-only Python `uv` training/eval (`ml/AGENTS.md` holds Colab/ML rules; never required at runtime).

## Irreducible Invariants (Not Enforced by Linter Alone)
1. **Zero Cloud Keys & Zero Python in Runtime**: `crates/*` and `apps/kora-desktop` run 100% offline with graceful v3 RRF fallback when local ONNX weights are absent.
2. **Never Hold DB Mutex Across I/O or Inference**: Release `KoraEngine`'s `Mutex<Connection>` before ONNX embedding/gate inference, L0 log scanning, folder import I/O, or HTTP calls.
3. **Instant Boot (`< 200 ms`)**: Bind loopback first and initialize engine asynchronously; never block Tauri window creation.
4. **Inbox Isolation & KV Prefix Stability**: `inbox`/`superseded` never enter `compile_briefing()` or default recall; pinned order stays deterministic by `(kind_rank, id)`.
5. **Read-Only L0 + Pre-SQLite Redaction**: Never mutate external agent logs; always run `redact_secrets()` before SQLite insert.
6. **Vendor-Neutral UI Copy**: Keep generic UI copy cross-agent neutral; show raw tool names/enums only inside explicit code blocks.

## Working Protocol & Verification
- Follow `narrow-pr-flow` (1 small Issue / 1 narrow PR = 1 fresh conversation) and restate goal + scope + verification command before editing.
- Enforcement matrix & specs: [docs/rules.md](docs/rules.md) · [docs/benchmarks/kora-qa-standard.md](docs/benchmarks/kora-qa-standard.md) · [AGENT_SETUP.md](AGENT_SETUP.md)

```powershell
# Core & Desktop
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
cd apps/kora-desktop/src-tauri && cargo test && cargo clippy --all-targets -- -D warnings
cd apps/kora-desktop && npm run typecheck && npm test && npm run build

# 5-Tier Kora-QA (L1-L4; invoke kora-qa skill for L5 Apple HIG visual audit)
$env:HTTP_PROXY=""; $env:HTTPS_PROXY=""; $env:ALL_PROXY=""
python qa/run_qa.py --tiers L1,L2,L3,L4 --compare docs/benchmarks/qa-runs/v4.1.0-rc2.json
```
