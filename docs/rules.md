# Kora Engineering Rules & Enforcement Matrix

Kora follows **Verification > Prose**: every rule that can be checked mechanically lives in tests, Clippy, CI, `Kora-QA`, or `.agents/hooks.json` rather than relying on long-context prose memory.

---

## 1. Automated Hard Gates (Enforced by Code, CI, QA & Hooks)

| Former Rule | Invariant | Automated Enforcer |
| :--- | :--- | :--- |
| Memory Safety | Zero `unsafe` Rust code in core/MCP/server | `#![forbid(unsafe_code)]` + `cargo clippy --all-targets -- -D warnings` |
| SQLite WAL & Multi-Agent Concurrency | WAL mode, `busy_timeout=5000`, `0` `SQLITE_BUSY` across 4 agents | `L1.wal_multi_agent` (`qa/suites/l1_core_perf.py`) |
| Non-Blocking Bulk Import & Lock Granularity | 1 MB import `< 3 s`, `/health` p99 `< 100 ms` during live ingest | `L1.import_throughput`, `L1.concurrent_health`, `engine::notes::tests::status_stays_responsive_while_ingest_embeds` |
| Inbox & Superseded Zero-Leakage | Drafts/superseded never enter briefing or default recall | `crates/kora-core/tests/m1_core.rs` (`unified_find_and_compile_context_hide_inbox_and_superseded`) |
| 6-Source L0 Redaction & Idempotency | Zero raw secrets in `raw_events`; re-scan inserts `0` duplicates | `L1.l0_redaction_and_dedup` + `crates/kora-core/tests/v4_m1_ingest.rs` |
| Dreaming Noise Filter & Quality Guard | Skips boilerplate/logs; rejects raw code/low-quality proposals | `L1.dream_noise_and_quality` |
| Local `Kora-Gate` & Shared Voice Contract | Frozen `exp03b` gate + live Rust `ort` parity + WhisperFlow `:18000` mock/live | `L2.gate_devbench`, `L2.gate_rust_python_parity`, `L2.voice_contract_mock`, `L2.voice_live_shared` |
| Multi-Agent MCP Strict Schema & 10 Clients | Strict JSON Schema, 3 MCP versions, 10 client configs + Skill drift | `L3.mcp_strict_schema`, `L3.mcp_protocol_negotiation`, `L3.client_config_roundtrip` |
| Apple HIG Geometry, Copy Neutrality & Zero Code Leaks | Zero console errors, zero overflow, zero vertical button crush, zero split badges, zero `##`/`kora_*`/enum leaks | `L4.*` Playwright 4-quadrant suite + `skills/kora-qa/SKILL.md` L5 rubric |
| Git Hygiene & Narrow PR Guard | No force-push / accidental direct push to `main`; no `_cursor_*.md`, `.sqlite`, `.onnx`, or `.env` commits | `.agents/hooks.json` (`guard_git.py`) + `.gitignore` + GitHub Actions CI |
| ML Zero-Leakage & Precision Discipline | Frozen benchmarks read-only, `FrozenLeakFilter`, T4 FP16 vs L4 BF16 | `ml/AGENTS.md` + `ml/tests/` (`uv run pytest`) |

---

## 2. Six Irreducible Human-Judgment Invariants

Only rules that static tools cannot yet prove in full remain here (mirrored in root [AGENTS.md](../AGENTS.md)):

1. **Zero Cloud LLM Keys & Zero Python in Runtime**: Desktop and Rust crates must never require external LLM API keys or a Python runtime; ONNX models run via C++ `ort` with graceful v3 RRF fallback when weights are absent.
2. **Never Hold DB Mutex Across I/O or Neural Inference**: Release `KoraEngine`'s `Mutex<Connection>` before ONNX embedding/gate inference, L0 scanning, folder scanning, PDF parsing, or HTTP calls.
3. **Instant Desktop Startup (`< 200 ms`)**: Bind local loopback first and initialize `KoraEngine` asynchronously; never block Tauri window creation.
4. **KV-Cache Prefix Stability & Human-Centered Layout**: Organize strictly by `$KORA_HOME` + `space` tags (no `.git/.pkb/` silos); order pinned briefing items deterministically by `(kind_rank, id)` so upstream LLM KV prefix caches stay warm.
5. **Windows C-Drive Protection & CJK+English First-Class**: Default `$KORA_HOME` to `D:\kora_data` when `D:\` exists and caches to `D:\hf_cache`; treat mixed Chinese–English technical text as first-class across tokenizers, graph, and UI.
6. **Real-Artifact Release Gate**: Before shipping a desktop installer or CLI release, verify the real compiled release binary with `qa/run_qa.py --tiers L1,L2,L3,L4` and an L5 visual audit (`skills/kora-qa/SKILL.md`).
